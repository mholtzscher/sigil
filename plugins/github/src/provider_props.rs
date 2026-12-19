use super::*;
use tear_pbt::prelude::*;

fn response(status: u16, headers: &[(&str, &str)], body: String) -> GraphQl {
    let mut builder = Response::builder().status(status);
    for &(k, v) in headers {
        builder = builder.header(k, v);
    }
    let base = builder.body(()).unwrap();
    GraphQl {
        token: "fixture".into(),
        send: Box::new(move |_| {
            Ok(base
                .clone()
                .map(|_| ureq::Body::builder().data(body.clone())))
        }),
    }
}

fn data(d: Value) -> GraphQl {
    response(200, &[], json!({"data":d,"extra":1}).to_string())
}

#[tear_pbt::test]
fn repository_connections() {
    let row = gens::tuple((
        gens::constant_from(["live", "live", "archived", "null"]),
        gens::u8_range(0..=3),
        gens::bool(),
        gens::bool(),
        gens::bool(),
        gens::bool(),
    ));
    let cases = (
        gens::vec(row, 0..=7),
        gens::string().max_len(8),
        gens::bool(),
        gens::constant_from(["nameWithOwner", "url", "isPrivate", "isFork"]),
    );
    property(cases, |cx, (rows, cursor, more, field)| {
        let mut expected = vec![];
        let mut nodes = vec![];
        for (kind, id, private, fork, desc, pushed) in rows {
            cx.collect(kind);
            if kind == "null" {
                nodes.push(Value::Null);
                continue;
            }
            let r = Repo {
                name_with_owner: format!("a/r{id}"),
                url: format!("https://github.com/a/r{id}"),
                description: desc.then(|| format!("desc{id}")),
                private,
                fork,
                pushed_at: pushed.then(|| format!("2026-01-0{}T00:00:00Z", id + 1)),
            };
            let mut node = json!({
                "nameWithOwner":r.name_with_owner,
                "url":r.url,
                "description":r.description,
                "isPrivate":private,
                "isFork":fork,
                "pushedAt":r.pushed_at,
                "isArchived":kind=="archived",
                "extra":id
            });
            if !desc {
                node.as_object_mut().unwrap().remove("description");
            }
            nodes.push(node);
            if kind == "live" {
                expected.push(r);
            }
        }
        let check = |c: &Value, valid: bool| {
            let api = data(json!({"viewer":{"repositories":c},"organization":{"repositories":c}}));
            for result in [api.viewer_repos(None), api.org_repos("team", None)] {
                if valid {
                    let page = result.unwrap();
                    assert_eq!(page.repos, expected);
                    assert_eq!(page.next.as_ref(), more.then_some(&cursor));
                } else {
                    assert_eq!(result.err(), Some(Error::Decode));
                }
            }
        };
        let mut c = json!({"nodes":nodes,"pageInfo":{"hasNextPage":more,"endCursor":cursor}});
        check(&c, true);
        c["pageInfo"]["endCursor"] = Value::Null;
        check(&c, !more);
        c["pageInfo"].as_object_mut().unwrap().remove("endCursor");
        check(&c, !more);
        c["pageInfo"]["hasNextPage"] = json!("false");
        check(&c, false);
        c["pageInfo"] = json!({"hasNextPage":false});
        c["nodes"] = json!([{"nameWithOwner":"a/b","url":"u","isPrivate":true,"isFork":false}]);
        c["nodes"][0].as_object_mut().unwrap().remove(field);
        check(&c, false);
        c["nodes"] = Value::Null;
        check(&c, false);
    })
    .cover("archived", 5.0)
    .cover("null", 5.0)
    .cover("live", 10.0)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn search_groups() {
    let checks = [
        (None, Checks::None),
        (Some("SUCCESS"), Checks::Passing),
        (Some("FAILURE"), Checks::Failing),
        (Some("ERROR"), Checks::Failing),
        (Some("PENDING"), Checks::Pending),
        (Some("EXPECTED"), Checks::Pending),
    ];
    let reviews = [
        (None, Review::None),
        (Some("APPROVED"), Review::Approved),
        (Some("CHANGES_REQUESTED"), Review::ChangesRequested),
        (Some("REVIEW_REQUIRED"), Review::Required),
    ];
    let group = || {
        gens::vec(
            gens::tuple((
                gens::bool(),
                gens::u64_range(1..=4),
                gens::bool(),
                gens::constant_from(checks),
                gens::constant_from(reviews),
            )),
            0..=6,
        )
    };
    let cases = (
        group(),
        group(),
        group(),
        gens::constant_from([
            "number",
            "title",
            "url",
            "isDraft",
            "repository",
            "updatedAt",
            "headRefName",
        ]),
        gens::constant_from(["reviewRequested", "mine", "assigned"]),
    );
    property(cases, |cx, (requested, mine, assigned, field, key)| {
        let mut expected = PrGroups::default();
        let mut d = json!({});
        for (alias, rows, out) in [
            ("reviewRequested", requested, &mut expected.review_requested),
            ("mine", mine, &mut expected.mine),
            ("assigned", assigned, &mut expected.assigned),
        ] {
            let mut nodes = vec![];
            for (null, number, draft, (state, checks), (decision, review)) in rows {
                if null {
                    nodes.push(Value::Null);
                    cx.collect("null node");
                    continue;
                }
                cx.collect(state.unwrap_or("no checks"));
                cx.collect(decision.unwrap_or("no review"));
                let p = Pr {
                    repo: format!("a/r{number}"),
                    number,
                    title: format!("{alias}: Fix {number} 🦀"),
                    url: format!("https://github.com/a/r{number}/pull/{number}"),
                    branch: format!("fix/{number}"),
                    draft,
                    updated_at: format!("2026-01-0{number}T00:00:00Z"),
                    checks,
                    review,
                };
                let rollup = state.map(|s| json!({"state":s}));
                nodes.push(json!({
                    "number":number,
                    "title":p.title,
                    "url":p.url,
                    "headRefName":p.branch,
                    "isDraft":draft,
                    "updatedAt":p.updated_at,
                    "repository":{"nameWithOwner":p.repo},
                    "reviewDecision":decision,
                    "commits":{"nodes":[{"commit":{"statusCheckRollup":rollup}}]},
                    "extra":true
                }));
                out.push(p);
            }
            d[alias] = json!({"nodes":nodes});
        }
        let mut api = data(d.clone());
        let send = api.send;
        api.send = Box::new(move |req| {
            let body: Value = serde_json::from_str(req.body()).unwrap();
            let query = body["query"].as_str().unwrap();
            for (alias, qualifier) in [
                ("reviewRequested", "review-requested"),
                ("mine", "author"),
                ("assigned", "assignee"),
            ] {
                let search = format!(
                    r#"{alias}: search(type: ISSUE, first: 50, query: "is:pr is:open archived:false {qualifier}:@me")"#
                );
                assert!(query.lines().any(|line| line.trim_start().starts_with(&search)), "missing {search}");
            }
            send(req)
        });
        assert_eq!(api.pull_requests(), Ok(expected));
        d[key]["nodes"] = json!([null,{"number":1,
                "title":"t",
                "url":"u",
                "isDraft":true,
                "headRefName":"b",
                "updatedAt":"d",
                "repository":{"nameWithOwner":"a/b"}}]);
        assert!(data(d.clone()).pull_requests().is_ok());
        for bad in [
            json!({
                "reviewDecision":"UNKNOWN"
            }),
            json!({
                "commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"UNKNOWN"}}}]}
            }),
        ] {
            let mut invalid = d.clone();
            invalid[key]["nodes"][1]
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert_eq!(data(invalid).pull_requests(), Err(Error::Decode));
        }
        d[key]["nodes"][1].as_object_mut().unwrap().remove(field);
        assert_eq!(data(d.clone()).pull_requests(), Err(Error::Decode));
        d[key] = json!({});
        assert_eq!(data(d).pull_requests(), Err(Error::Decode));
    })
    .cover("null node", 10.0)
    .cover("EXPECTED", 2.0)
    .cover("CHANGES_REQUESTED", 2.0)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn http_classification() {
    let cases = (
        gens::constant_from([100u16, 199, 300, 302, 404, 418, 500, 503, 599]),
        gens::constant_from([200u16, 201, 206, 299]),
        gens::constant_from(["1", "10", "00"]),
        gens::constant_from(["0", "5", "Wed, 21 Oct 2015 07:28:00 GMT"]),
        gens::string().max_len(8),
    );
    property(cases, |cx, (other, success, remaining, retry, login)| {
        cx.collect(format!("HTTP {other}"));
        let valid = json!({"data":{"viewer":{"login":login,"extra":true}}}).to_string();
        let headers = [
            vec![],
            vec![("X-RateLimit-Remaining", remaining)],
            vec![("Retry-After", retry)],
            vec![("X-RateLimit-Remaining", "0")],
            vec![("retry-after", retry), ("x-ratelimit-remaining", remaining)],
        ];
        let secondary = json!({"message":"Exceeded SECONDARY Rate LIMIT!"}).to_string();
        let unrelated = json!({
            "message":"denied",
            "other":"secondary rate limit"
        })
        .to_string();
        for (body, plain) in [
            (valid.as_str(), Error::Http(403)),
            ("bad JSON", Error::Http(403)),
            (&unrelated, Error::Http(403)),
            (&secondary, Error::RateLimited),
            ("Secondary rate limit exceeded", Error::RateLimited),
        ] {
            for h in &headers {
                for (status, error) in [
                    (401, Error::Unauthorized),
                    (429, Error::RateLimited),
                    (other, Error::Http(other)),
                ] {
                    assert_eq!(response(status, h, body.into()).viewer(), Err(error));
                }
            }
            for h in &headers[..2] {
                assert_eq!(response(403, h, body.into()).viewer(), Err(plain.clone()));
            }
            for h in &headers[2..] {
                assert_eq!(
                    response(403, h, body.into()).viewer(),
                    Err(Error::RateLimited)
                );
            }
        }
        for h in &headers {
            assert_eq!(
                response(success, h, valid.clone()).viewer(),
                Ok(login.clone())
            );
            assert_eq!(
                response(success, h, valid[..valid.len() - 1].into()).viewer(),
                Err(Error::Decode)
            );
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn graphql_envelopes() {
    let cases = (
        gens::string().max_len(8),
        gens::alphanumeric().min_len(1).max_len(6),
        gens::usize_range(1..=5),
        gens::constant_from(["NOT_FOUND", "INTERNAL", "UNKNOWN", ""]),
        gens::bool(),
    );
    property(cases, |cx, (login, org, count, kind, first)| {
        cx.collect(if first { "first error" } else { "last error" });
        let viewer = json!({"viewer":{"login":login,"extra":true}});
        let mut errors = vec![
            json!({
                "type":"FORBIDDEN",
                "path":["viewer",
                "organization"]
            });
            count
        ];
        let api = |data: &Value, errors: &[Value]| {
            response(200, &[], json!({"data":data,"errors":errors}).to_string())
        };
        assert_eq!(api(&viewer, &errors).viewer(), Ok(login));
        for bad in [Value::Null, json!({}), json!({"viewer":{"login":0}})] {
            assert_eq!(api(&bad, &errors).viewer(), Err(Error::Decode));
        }
        for bad in [Value::Null, json!({}), json!("FORBIDDEN")] {
            assert_eq!(
                response(200, &[], json!({"data":viewer,"errors":bad}).to_string()).viewer(),
                Err(Error::Decode)
            );
        }
        let organization = json!({
            "organization":{"repositories":{"nodes":[],
            "pageInfo":{"hasNextPage":false}}}
        });
        assert!(api(&organization, &errors).org_repos(&org, None).is_ok());
        let unavailable = Some(Error::OrgUnavailable(org.clone()));
        assert_eq!(
            api(&json!({"organization":null}), &errors)
                .org_repos(&org, None)
                .err(),
            unavailable
        );
        let index = if first { 0 } else { count };
        errors.insert(index, json!({"type":kind}));
        assert_eq!(api(&viewer, &errors).viewer(), Err(Error::Decode));
        errors[index] = json!({"message":"missing type"});
        assert_eq!(api(&viewer, &errors).viewer(), Err(Error::Decode));
        errors[index] = json!({"path":["organization","repositories"],"type":"FORBIDDEN"});
        assert_eq!(
            api(&organization, &errors).org_repos(&org, None).err(),
            unavailable
        );
        errors.insert(index, json!({"type":"RATE_LIMITED"}));
        for d in [&organization, &Value::Null] {
            assert_eq!(
                api(d, &errors).org_repos(&org, None).err(),
                Some(Error::RateLimited)
            );
        }
        assert_eq!(api(&viewer, &errors).viewer(), Err(Error::RateLimited));
    })
    .cover("first error", 10.0)
    .cover("last error", 10.0)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn authorization_and_variables() {
    let cases = (
        gens::alphanumeric().max_len(6),
        gens::constant_from(["", " ", "\t", "é", "🦀", "\r", "\n", "\0", "\x7f"]),
        gens::alphanumeric().min_len(1).max_len(8),
        gens::string().max_len(8),
        gens::bool(),
    );
    property(cases, |cx, (suffix, special, org, cursor, paged)| {
        // The marker cannot collide with generated variables or GraphQL syntax.
        let marker = format!("test-secret-{suffix}");
        let token = format!("{special}{marker}{special}");
        let invalid = !special.is_ascii() || matches!(special, "\r" | "\n" | "\0" | "\x7f");
        cx.collect(if invalid { "invalid header" } else { "sent" });
        let after = paged.then_some(cursor.as_str());
        for (operation, variables) in [
            ("viewer", json!({})),
            ("repos", json!({"after":after})),
            ("organization", json!({"after":after,"org":org})),
            ("search", json!({})),
        ] {
            let secret = token.clone();
            let needle = marker.clone();
            let api =
                GraphQl {
                    token: token.clone(),
                    send: Box::new(move |req| {
                        assert!(!invalid);
                        assert_eq!(req.method(), "POST");
                        assert_eq!(req.uri(), "https://api.github.com/graphql");
                        assert_eq!(req.headers().len(), 3);
                        let auth = &req.headers()["Authorization"];
                        assert!(auth.is_sensitive());
                        assert!(auth.as_bytes() == format!("bearer {secret}").as_bytes());
                        assert!(!req.headers()["User-Agent"].is_empty());
                        assert_eq!(req.headers()["Content-Type"], "application/json");
                        assert!(!format!("{req:?}").contains(&needle));
                        assert!(!req.body().contains(&needle));
                        let body: Value = serde_json::from_str(req.body()).unwrap();
                        assert_eq!(body["variables"], variables);
                        assert!(body["query"].as_str().unwrap().contains(
                            if operation == "repos" {
                                "repositories"
                            } else {
                                operation
                            }
                        ));
                        Err(ureq::Error::Io(std::io::Error::other(secret.clone())))
                    }),
                };
            let error = match operation {
                "viewer" => api.viewer().unwrap_err(),
                "repos" => api.viewer_repos(after).err().unwrap(),
                "organization" => api.org_repos(&org, after).err().unwrap(),
                _ => api.pull_requests().unwrap_err(),
            };
            assert!(!format!("{error} {error:?}").contains(&marker));
            assert_eq!(
                error,
                if invalid {
                    Error::Unauthorized
                } else {
                    Error::Network
                }
            );
        }
        for status in [200, 401, 403, 429, 500] {
            let mut api = response(
                status,
                &[],
                json!({"message":token,"data":{"organization":null}}).to_string(),
            );
            api.token = token.clone();
            for error in [
                api.viewer().unwrap_err(),
                api.org_repos(&org, None).err().unwrap(),
            ] {
                assert!(!format!("{error} {error:?}").contains(&marker));
            }
        }
    })
    .cover("sent", 10.0)
    .cover("invalid header", 10.0)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn viewer_body_limit() {
    const LIMIT: usize = 8 * 1024 * 1024;
    property(
        (gens::string().max_len(8), gens::usize_range(0..=10)),
        |cx, (login, padding)| {
            cx.collect(if login.is_empty() {
                "empty login"
            } else {
                "nonempty login"
            });
            let mut body = json!({"data":{"viewer":{"login":login}}}).to_string();
            body.push_str(&" ".repeat(padding));
            let expected = if body.len() > LIMIT {
                Err(Error::Decode)
            } else {
                Ok(login)
            };
            assert_eq!(response(200, &[], body).viewer(), expected);
        },
    )
    // Pay for the multi-megabyte fixtures only at the two boundary examples.
    .example((
        "a".into(),
        LIMIT - r#"{"data":{"viewer":{"login":"a"}}}"#.len(),
    ))
    .example((
        "a".into(),
        LIMIT + 1 - r#"{"data":{"viewer":{"login":"a"}}}"#.len(),
    ))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
