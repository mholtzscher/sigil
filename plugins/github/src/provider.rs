use crate::{Checks, Error, Pr, PrGroups, Repo, Review};
use serde_json::{Value, json};
use std::time::Duration;
use ureq::http::{HeaderValue, Request, Response};

pub struct RepoPage {
    pub repos: Vec<Repo>,
    pub next: Option<String>,
}

pub trait Provider: Send + Sync {
    /// The token owner's login.
    fn viewer(&self) -> Result<String, Error>;
    /// Non-archived repositories with affiliations OWNER, COLLABORATOR and ORGANIZATION_MEMBER, 100 per page.
    fn viewer_repos(&self, after: Option<&str>) -> Result<RepoPage, Error>;
    /// `organization(login:).repositories(isArchived: false)`, 100 per page.
    fn org_repos(&self, org: &str, after: Option<&str>) -> Result<RepoPage, Error>;
    /// One request with three aliased `search(type: ISSUE, first: 50)` queries:
    /// "is:pr is:open archived:false" plus review-requested:@me, author:@me, assignee:@me.
    fn pull_requests(&self) -> Result<PrGroups, Error>;
}

const REPOS: &str = r"
fragment Repos on RepositoryConnection {
  nodes { nameWithOwner url description isPrivate isFork pushedAt isArchived }
  pageInfo { hasNextPage endCursor }
}";
const VIEWER_REPOS: &str = r"
query($after: String) {
  viewer {
    repositories(first: 100, after: $after, isArchived: false,
      affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER],
      ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER],
      orderBy: {field: PUSHED_AT, direction: DESC}) { ...Repos }
  }
}";
const ORG_REPOS: &str = r"
query($org: String!, $after: String) {
  organization(login: $org) {
    repositories(first: 100, after: $after, isArchived: false,
      orderBy: {field: PUSHED_AT, direction: DESC}) { ...Repos }
  }
}";
const PULL_REQUESTS: &str = r#"
query {
  reviewRequested: search(type: ISSUE, first: 50, query: "is:pr is:open archived:false review-requested:@me") { ...Results }
  mine: search(type: ISSUE, first: 50, query: "is:pr is:open archived:false author:@me") { ...Results }
  assigned: search(type: ISSUE, first: 50, query: "is:pr is:open archived:false assignee:@me") { ...Results }
}
fragment Results on SearchResultItemConnection {
  nodes {
    ... on PullRequest {
      number title url isDraft headRefName updatedAt reviewDecision
      repository { nameWithOwner }
      commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
    }
  }
}"#;

type SendRequest =
    dyn Fn(Request<String>) -> Result<Response<ureq::Body>, ureq::Error> + Send + Sync;

pub struct GraphQl {
    send: Box<SendRequest>,
    token: String,
}

impl GraphQl {
    pub fn new(token: String) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            send: Box::new(move |request| agent.run(request)),
            token,
        }
    }

    fn query(&self, query: &str, variables: Value) -> Result<Value, Error> {
        let mut auth = HeaderValue::from_str(&format!("bearer {}", self.token))
            .map_err(|_| Error::Unauthorized)?;
        auth.set_sensitive(true);
        let request = Request::post("https://api.github.com/graphql")
            .header("Authorization", auth)
            .header("User-Agent", concat!("sigil/", env!("CARGO_PKG_VERSION")))
            .header("Content-Type", "application/json")
            .body(json!({ "query": query, "variables": variables }).to_string())
            .map_err(|_| Error::Network)?;
        let mut response = (self.send)(request).map_err(|_| Error::Network)?;
        let headers = response.headers();
        let status = response.status().as_u16();
        match status {
            200..=299 => {}
            401 => return Err(Error::Unauthorized),
            429 => return Err(Error::RateLimited),
            403 if headers.contains_key("retry-after")
                || headers
                    .get("x-ratelimit-remaining")
                    .is_some_and(|v| v == "0") =>
            {
                return Err(Error::RateLimited);
            }
            403 => {} // Check the body for a secondary rate limit.
            code => return Err(Error::Http(code)),
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()
            .map_err(|err| match err {
                ureq::Error::BodyExceedsLimit(_) => Error::Decode,
                _ => Error::Network,
            })?;
        if status == 403 {
            let body = serde_json::from_slice::<Value>(&bytes).ok();
            let message = match &body {
                Some(value) => value["message"].as_str().unwrap_or_default(),
                None => std::str::from_utf8(&bytes).unwrap_or_default(),
            };
            return Err(
                if message
                    .to_ascii_lowercase()
                    .contains("secondary rate limit")
                {
                    Error::RateLimited
                } else {
                    Error::Http(403)
                },
            );
        }
        let mut root: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Decode)?;
        let errors = match root.get("errors") {
            Some(Value::Array(errors)) => errors.as_slice(),
            None => &[],
            _ => return Err(Error::Decode),
        };
        if errors.iter().any(|e| e["type"] == "RATE_LIMITED") {
            return Err(Error::RateLimited);
        }
        if let Some(org) = variables["org"].as_str()
            && (root["data"].get("organization") == Some(&Value::Null)
                || errors.iter().any(|e| e["path"][0] == "organization"))
        {
            return Err(Error::OrgUnavailable(org.into()));
        }
        // GitHub can redact individual nodes while returning the accessible results.
        if root["data"].is_null() || errors.iter().any(|e| e["type"] != "FORBIDDEN") {
            return Err(Error::Decode);
        }
        Ok(root.get_mut("data").ok_or(Error::Decode)?.take())
    }
}

impl Provider for GraphQl {
    fn viewer(&self) -> Result<String, Error> {
        let data = self.query("query { viewer { login } }", json!({}))?;
        text(&data["viewer"]["login"])
    }

    fn viewer_repos(&self, after: Option<&str>) -> Result<RepoPage, Error> {
        let data = self.query(&format!("{VIEWER_REPOS}{REPOS}"), json!({ "after": after }))?;
        page(&data["viewer"]["repositories"])
    }

    fn org_repos(&self, org: &str, after: Option<&str>) -> Result<RepoPage, Error> {
        let data = self.query(
            &format!("{ORG_REPOS}{REPOS}"),
            json!({ "org": org, "after": after }),
        )?;
        page(&data["organization"]["repositories"])
    }

    fn pull_requests(&self) -> Result<PrGroups, Error> {
        let data = self.query(PULL_REQUESTS, json!({}))?;
        let group = |key: &str| {
            nodes(&data[key])?
                .map(pull_request)
                .collect::<Result<Vec<_>, Error>>()
        };
        Ok(PrGroups {
            review_requested: group("reviewRequested")?,
            mine: group("mine")?,
            assigned: group("assigned")?,
        })
    }
}

fn nodes(connection: &Value) -> Result<impl Iterator<Item = &Value>, Error> {
    connection["nodes"]
        .as_array()
        .map(|nodes| nodes.iter().filter(|node| !node.is_null()))
        .ok_or(Error::Decode)
}

fn text(value: &Value) -> Result<String, Error> {
    value.as_str().map(String::from).ok_or(Error::Decode)
}

fn page(connection: &Value) -> Result<RepoPage, Error> {
    let info = &connection["pageInfo"];
    let next = info["hasNextPage"]
        .as_bool()
        .ok_or(Error::Decode)?
        .then(|| text(&info["endCursor"]))
        .transpose()?;
    let mut repos = Vec::new();
    for node in nodes(connection)? {
        if node["isArchived"] == true {
            continue;
        }
        repos.push(Repo {
            name_with_owner: text(&node["nameWithOwner"])?,
            url: text(&node["url"])?,
            description: node["description"].as_str().map(String::from),
            private: node["isPrivate"].as_bool().ok_or(Error::Decode)?,
            fork: node["isFork"].as_bool().ok_or(Error::Decode)?,
            pushed_at: node["pushedAt"].as_str().map(String::from),
        });
    }
    Ok(RepoPage { repos, next })
}

fn pull_request(node: &Value) -> Result<Pr, Error> {
    let rollup = &node["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    let checks = match rollup["state"].as_str() {
        Some("SUCCESS") => Checks::Passing,
        Some("FAILURE" | "ERROR") => Checks::Failing,
        Some("PENDING" | "EXPECTED") => Checks::Pending,
        None if rollup["state"].is_null() => Checks::None,
        _ => return Err(Error::Decode),
    };
    let review = match node["reviewDecision"].as_str() {
        Some("APPROVED") => Review::Approved,
        Some("CHANGES_REQUESTED") => Review::ChangesRequested,
        Some("REVIEW_REQUIRED") => Review::Required,
        None if node["reviewDecision"].is_null() => Review::None,
        _ => return Err(Error::Decode),
    };
    Ok(Pr {
        repo: text(&node["repository"]["nameWithOwner"])?,
        number: node["number"].as_u64().ok_or(Error::Decode)?,
        title: text(&node["title"])?,
        url: text(&node["url"])?,
        branch: text(&node["headRefName"])?,
        draft: node["isDraft"].as_bool().ok_or(Error::Decode)?,
        updated_at: text(&node["updatedAt"])?,
        checks,
        review,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const TOKEN: &str = "private-test-token";

    fn fixture(
        status: u16,
        header: Option<(&'static str, &'static str)>,
        body: String,
        check: impl Fn(Value) + Send + Sync + 'static,
    ) -> GraphQl {
        GraphQl {
            token: TOKEN.into(),
            send: Box::new(move |request| {
                assert_eq!(request.method(), "POST");
                assert_eq!(request.uri(), "https://api.github.com/graphql");
                assert_eq!(
                    request.headers()["Authorization"],
                    format!("bearer {TOKEN}")
                );
                assert_eq!(
                    request.headers()["User-Agent"],
                    concat!("sigil/", env!("CARGO_PKG_VERSION"))
                );
                assert_eq!(request.headers()["Content-Type"], "application/json");
                assert_eq!(request.headers().len(), 3);
                assert!(!format!("{request:?}").contains(TOKEN));
                check(serde_json::from_str(request.body()).unwrap());
                let mut response = Response::builder().status(status);
                if let Some((key, value)) = header {
                    response = response.header(key, value);
                }
                Ok(response
                    .body(ureq::Body::builder().data(body.clone()))
                    .unwrap())
            }),
        }
    }

    #[test]
    fn viewer_and_pages() {
        let api = fixture(
            200,
            None,
            r#"{"data":{"viewer":{"login":"ada"}}}"#.into(),
            |req| {
                assert_eq!(req["query"], "query { viewer { login } }");
                assert_eq!(req["variables"], json!({}));
            },
        );
        assert_eq!(api.viewer().unwrap(), "ada");
        let mut connection = json!({
            "nodes":[{"isArchived":true},{"nameWithOwner":"a/b","url":"https://github.com/a/b","isPrivate":true,"isFork":false,"description":null,"pushedAt":"2026-01-01T00:00:00Z","isArchived":false}],
            "pageInfo":{"hasNextPage":true,"endCursor":"next"}
        });
        let api = fixture(
            200,
            None,
            json!({"data":{"viewer":{"repositories":connection}}}).to_string(),
            |req| {
                assert_eq!(req["variables"], json!({"after":"cursor"}));
                let query = req["query"].as_str().unwrap();
                for part in [
                    "affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]",
                    "ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]",
                    "first: 100, after: $after, isArchived: false",
                    "field: PUSHED_AT, direction: DESC",
                ] {
                    assert!(query.contains(part));
                }
            },
        );
        let page = api.viewer_repos(Some("cursor")).unwrap();
        assert_eq!(page.next.as_deref(), Some("next"));
        assert_eq!(
            page.repos,
            [Repo {
                name_with_owner: "a/b".into(),
                url: "https://github.com/a/b".into(),
                private: true,
                fork: false,
                description: None,
                pushed_at: Some("2026-01-01T00:00:00Z".into())
            }]
        );
        connection["pageInfo"]["hasNextPage"] = json!(false);
        let api = fixture(
            200,
            None,
            json!({"data":{"organization":{"repositories":connection}}}).to_string(),
            |req| {
                assert_eq!(req["variables"], json!({"after":"next","org":"a"}));
                let query = req["query"].as_str().unwrap();
                assert!(query.contains("organization(login: $org)"));
                assert!(query.contains("first: 100, after: $after, isArchived: false"));
            },
        );
        let last = api.org_repos("a", Some("next")).unwrap();
        assert_eq!(last.next, None);
        assert_eq!(last.repos, page.repos);
    }

    #[test]
    fn aliased_searches_preserve_duplicates_and_states() {
        let pr = |state: Option<&str>, review: Option<&str>| {
            json!({
                "number":42,"title":"Fix","url":"https://github.com/a/b/pull/42","isDraft":true,
                "headRefName":"fix","updatedAt":"2026-02-01T00:00:00Z","reviewDecision":review,
                "repository":{"nameWithOwner":"a/b"},
                "commits":{"nodes":[{"commit":{"statusCheckRollup":state.map(|s|json!({"state":s}))}}]}
            })
        };
        let body = json!({"data":{
            "reviewRequested":{"nodes":[pr(Some("SUCCESS"),Some("APPROVED")),pr(None,None)]},
            "mine":{"nodes":[pr(Some("FAILURE"),Some("CHANGES_REQUESTED")),pr(Some("ERROR"),None)]},
            "assigned":{"nodes":[pr(Some("PENDING"),Some("REVIEW_REQUIRED")),pr(Some("EXPECTED"),None)]}
        }});
        let api = fixture(200, None, body.to_string(), |req| {
            let query = req["query"].as_str().unwrap();
            assert_eq!(query.matches("search(type: ISSUE, first: 50").count(), 3);
            for qualifier in ["review-requested", "author", "assignee"] {
                assert!(query.contains(&format!("is:pr is:open archived:false {qualifier}:@me")));
            }
        });
        let expected = |checks, review| Pr {
            repo: "a/b".into(),
            number: 42,
            title: "Fix".into(),
            url: "https://github.com/a/b/pull/42".into(),
            branch: "fix".into(),
            draft: true,
            updated_at: "2026-02-01T00:00:00Z".into(),
            checks,
            review,
        };
        assert_eq!(
            api.pull_requests().unwrap(),
            PrGroups {
                review_requested: vec![
                    expected(Checks::Passing, Review::Approved),
                    expected(Checks::None, Review::None)
                ],
                mine: vec![
                    expected(Checks::Failing, Review::ChangesRequested),
                    expected(Checks::Failing, Review::None)
                ],
                assigned: vec![
                    expected(Checks::Pending, Review::Required),
                    expected(Checks::Pending, Review::None)
                ],
            }
        );
    }

    fn safe(error: Error, expected: Error) {
        assert!(!format!("{error:?} {error}").contains(TOKEN));
        assert_eq!(error, expected);
    }

    #[test]
    fn http_and_transport_errors() {
        let check = |code, header, expected| {
            safe(
                fixture(code, header, TOKEN.into(), |_| {})
                    .viewer()
                    .unwrap_err(),
                expected,
            );
        };
        check(401, None, Error::Unauthorized);
        for code in [403, 429] {
            check(code, Some(("Retry-After", "5")), Error::RateLimited);
            check(
                code,
                Some(("X-RateLimit-Remaining", "0")),
                Error::RateLimited,
            );
            let expected = if code == 429 {
                Error::RateLimited
            } else {
                Error::Http(403)
            };
            check(code, Some(("X-RateLimit-Remaining", "1")), expected.clone());
            check(code, None, expected);
        }
        for code in [302, 404, 500] {
            check(code, None, Error::Http(code));
        }
        check(200, None, Error::Decode);
        let api = GraphQl {
            token: TOKEN.into(),
            send: Box::new(|_| {
                Err(ureq::Error::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    TOKEN,
                )))
            }),
        };
        safe(api.viewer().unwrap_err(), Error::Network);
    }

    #[test]
    fn rate_limits_and_body_limit() {
        for (status, body, expected) in [
            (
                403,
                json!({"message":"You have exceeded a secondary rate limit. Please wait."}),
                Error::RateLimited,
            ),
            (
                403,
                json!({"message":"Resource not accessible by integration"}),
                Error::Http(403),
            ),
            (
                200,
                json!({"data":{"viewer":{"login":"ada"}},"errors":[{"type":"RATE_LIMITED","path":["viewer","login"]}]}),
                Error::RateLimited,
            ),
        ] {
            safe(
                fixture(status, None, body.to_string(), |_| {})
                    .viewer()
                    .unwrap_err(),
                expected,
            );
        }
        let mut body = r#"{"data":{"viewer":{"login":"ada"}}}"#.to_string();
        body.push_str(&" ".repeat(8 * 1024 * 1024));
        safe(
            fixture(200, None, body, |_| {}).viewer().unwrap_err(),
            Error::Decode,
        );
    }

    #[test]
    fn partial_repositories() {
        let body = json!({
            "data":{"viewer":{"repositories":{
                "nodes":[null,{"nameWithOwner":"a/b","url":"https://github.com/a/b","isPrivate":false,"isFork":false}],
                "pageInfo":{"hasNextPage":true,"endCursor":"more"}
            }}},
            "errors":[{"type":"FORBIDDEN","path":["viewer","repositories","nodes",0]}]
        });
        let page = fixture(200, None, body.to_string(), |_| {})
            .viewer_repos(None)
            .unwrap();
        assert_eq!(page.repos.len(), 1);
        assert_eq!(page.repos[0].name_with_owner, "a/b");
        assert_eq!(page.next.as_deref(), Some("more"));
    }

    fn partial_search_fixture(error_type: &str) -> GraphQl {
        let body = json!({
            "data":{
                "reviewRequested":{"nodes":[null]},
                "mine":{"nodes":[null,{"number":1,"title":"Fix","url":"https://github.com/a/b/pull/1","isDraft":false,
                    "headRefName":"fix","updatedAt":"2026-02-01T00:00:00Z","repository":{"nameWithOwner":"a/b"}}]},
                "assigned":{"nodes":[]}
            },
            "errors":[{"type":"FORBIDDEN","path":["reviewRequested","nodes",0]},
                      {"type":error_type,"path":["mine","nodes",0]}]
        });
        fixture(200, None, body.to_string(), |_| {})
    }

    #[test]
    fn nested_not_found_rejects_partial_searches() {
        safe(
            partial_search_fixture("NOT_FOUND")
                .pull_requests()
                .unwrap_err(),
            Error::Decode,
        );
    }

    #[test]
    fn forbidden_search_nodes_are_skipped() {
        let groups = partial_search_fixture("FORBIDDEN").pull_requests().unwrap();
        assert!(groups.review_requested.is_empty());
        assert_eq!(groups.mine.len(), 1);
        assert_eq!(groups.mine[0].repo, "a/b");
    }

    #[test]
    fn graphql_errors() {
        for body in [
            json!({"data":{"organization":null}}),
            json!({"data":{"organization":{}},"errors":[{"message":TOKEN,"path":["organization","repositories"],"type":"FORBIDDEN"}]}),
        ] {
            let api = fixture(200, None, body.to_string(), |_| {});
            safe(
                api.org_repos("team", None).err().unwrap(),
                Error::OrgUnavailable("team".into()),
            );
        }
        let body = json!({"data":{"viewer":{"login":"ada"}},"errors":[{"message":TOKEN,"path":["viewer"]}]});
        safe(
            fixture(200, None, body.to_string(), |_| {})
                .viewer()
                .unwrap_err(),
            Error::Decode,
        );
    }
}

#[cfg(test)]
#[path = "provider_props.rs"]
mod props;
