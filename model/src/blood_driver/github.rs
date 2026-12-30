//! D8 GitHub driver: a generated Rust v1 snapshot goes to the real Blood
//! driver as JSON text; the returned snapshot must parse back to the
//! identical Rust value, and the projected sections / root route must
//! match the small, directly stated expectations below.

use super::*;
use serde::Deserialize;
use sigil_github::{Checks, Pr, PrGroups, Repo, Review, Snapshot};
use tear_pbt::prelude::*;

#[derive(Debug, Deserialize)]
struct SectionOut {
    title: Option<String>,
    #[serde(default)]
    keys: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Out {
    snapshot: Option<String>,
    #[serde(default)]
    sections: Vec<SectionOut>,
    suggestion: Option<String>,
    route: Option<String>,
    terms: Option<String>,
}

const CHECKS: [Checks; 4] = [
    Checks::Passing,
    Checks::Failing,
    Checks::Pending,
    Checks::None,
];
const REVIEWS: [Review; 4] = [
    Review::Approved,
    Review::ChangesRequested,
    Review::Required,
    Review::None,
];
const NAMES: [&str; 3] = ["acme/alpha", "acme/beta", "acme/gamma"];
const TOKENS: [&str; 3] = ["alpha", "beta", "gamma"];
const GH: [&str; 3] = ["gh", "GH", "gH"];
const PR: [&str; 3] = ["pr", "PR", "Pr"];

fn repo(
    name: &str,
    description: Option<&str>,
    private: bool,
    fork: bool,
    pushed_at: Option<&str>,
) -> Repo {
    Repo {
        name_with_owner: name.to_string(),
        url: format!("https://github.com/{name}"),
        description: description.map(str::to_string),
        private,
        fork,
        pushed_at: pushed_at.map(str::to_string),
    }
}

fn pr(
    repo: &str,
    number: u64,
    title: &str,
    branch: &str,
    draft: bool,
    checks: Checks,
    review: Review,
) -> Pr {
    Pr {
        repo: repo.to_string(),
        number,
        title: title.to_string(),
        url: format!("https://github.com/{repo}/pull/{number}"),
        branch: branch.to_string(),
        draft,
        checks,
        review,
        updated_at: "2026-01-02T03:04:05Z".to_string(),
    }
}

fn sections(out: &Out) -> Vec<(Option<String>, Vec<String>)> {
    out.sections
        .iter()
        .map(|s| (s.title.clone(), s.keys.clone()))
        .collect()
}

fn want(pairs: &[(&str, &[&str])]) -> Vec<(Option<String>, Vec<String>)> {
    pairs
        .iter()
        .map(|(t, ks)| {
            (
                Some((*t).to_string()),
                ks.iter().map(|k| (*k).to_string()).collect(),
            )
        })
        .collect()
}

fn call(
    d: &mut Driver,
    snapshot: &str,
    command: &str,
    recent: &[String],
    query: &str,
    root: &str,
) -> Out {
    d.request(serde_json::json!({
        "event": "github",
        "snapshot": snapshot,
        "command": command,
        "recent": recent,
        "query": query,
        "root": root,
    }))
    .expect("github driver request")
}

#[tear_pbt::test]
fn blood_github_driver_snapshot_and_routes() {
    property(
        (
            gens::tuple((
                gens::constant_from([None, Some("déjà vu"), Some("café plain"), Some("")]),
                gens::bool(),
                gens::bool(),
                gens::bool(),
                gens::usize_range(0..=3usize),
            )),
            gens::tuple((
                gens::usize_range(0..=3usize),
                gens::usize_range(0..=2usize),
                gens::usize_range(0..=2usize),
                gens::usize_range(0..=1usize),
            )),
            gens::tuple((
                gens::usize_range(0..=2usize),
                gens::constant_from(["café:x", "a:b:c", "東京:y", "plain"]),
                gens::constant_from(["mé", "octocat", "東京"]),
                gens::u64_range(0..=9u64),
            )),
        ),
        |_cx,
         (
            (desc, alpha_private, beta_fork, draft, ci),
            (ri, recent_pick, filter_pick, pr_mode),
            (case_pick, term, login, fetched),
        )| {
            let checks = CHECKS[ci];
            let review = REVIEWS[ri];
            let snapshot = Snapshot {
                version: 1,
                login: login.to_string(),
                fetched_at: 1_700_000_000 + fetched,
                repos: vec![
                    repo(
                        NAMES[0],
                        desc,
                        alpha_private,
                        false,
                        Some("2026-01-02T03:04:05Z"),
                    ),
                    repo(NAMES[1], None, false, beta_fork, None),
                    repo(
                        NAMES[2],
                        Some("troisième"),
                        !alpha_private,
                        beta_fork,
                        Some("2026-01-03T00:00:00Z"),
                    ),
                ],
                prs: PrGroups {
                    review_requested: vec![
                        pr(NAMES[2], 9, "Fix café", "fix-café", draft, checks, review),
                        pr(
                            NAMES[0],
                            2,
                            "Tidy docs",
                            "docs",
                            false,
                            CHECKS[(ci + 1) % 4],
                            REVIEWS[(ri + 2) % 4],
                        ),
                    ],
                    mine: vec![pr(
                        NAMES[0],
                        7,
                        "Draft idea",
                        "idea",
                        true,
                        Checks::Pending,
                        Review::None,
                    )],
                    assigned: vec![pr(
                        NAMES[1],
                        5,
                        "Patch beta",
                        "patch",
                        false,
                        Checks::Failing,
                        Review::Required,
                    )],
                },
            };
            let text = serde_json::to_string(&snapshot).expect("snapshot json");

            let (recent, want_repos) = match recent_pick {
                0 => (
                    vec![
                        "acme/beta".to_string(),
                        "missing/old".to_string(),
                        "acme/alpha".to_string(),
                    ],
                    want(&[
                        ("Recent", &["acme/beta", "acme/alpha"]),
                        ("Repositories", &["acme/gamma"]),
                    ]),
                ),
                1 => (
                    vec!["acme/gamma".to_string()],
                    want(&[
                        ("Recent", &["acme/gamma"]),
                        ("Repositories", &["acme/alpha", "acme/beta"]),
                    ]),
                ),
                _ => (
                    Vec::new(),
                    want(&[("Repositories", &["acme/alpha", "acme/beta", "acme/gamma"])]),
                ),
            };
            let (cmd, root) = if pr_mode == 0 {
                ("repos", format!("{} {term}", GH[case_pick]))
            } else {
                ("prs", format!("{} {} {term}", GH[case_pick], PR[case_pick]))
            };
            let want_route = (
                Some(format!("{cmd}:{term}")),
                Some(cmd.to_string()),
                Some(term.to_string()),
            );
            let route_of = |o: &Out| (o.suggestion.clone(), o.route.clone(), o.terms.clone());

            let mut d = Driver::open().expect("open driver");

            let out = call(&mut d, &text, "repos", &recent, "", &root);
            let back: Snapshot =
                serde_json::from_str(out.snapshot.as_deref().expect("snapshot returned"))
                    .expect("returned snapshot parses");
            assert_eq!(back, snapshot, "snapshot round-trips exactly");
            assert_eq!(sections(&out), want_repos, "repo recent/remainder sections");
            assert_eq!(route_of(&out), want_route, "root route");

            let hit = NAMES[filter_pick];
            let out = call(&mut d, &text, "repos", &[], TOKENS[filter_pick], &root);
            assert_eq!(
                sections(&out),
                want(&[("Results", &[hit])]),
                "filtered repo match"
            );

            let out = call(&mut d, &text, "prs", &[], "", &root);
            assert_eq!(
                sections(&out),
                want(&[
                    ("Review Requested", &["acme/gamma#9", "acme/alpha#2"]),
                    ("Created by Me", &["acme/alpha#7"]),
                    ("Assigned to Me", &["acme/beta#5"]),
                ]),
                "pr group order"
            );
            assert_eq!(route_of(&out), want_route, "root route on prs call");

            let mut v2 = snapshot;
            v2.version = 2;
            let out = call(
                &mut d,
                &serde_json::to_string(&v2).expect("v2 json"),
                "prs",
                &[],
                "",
                &root,
            );
            assert_eq!(out.snapshot, None, "v2 snapshot rejected");
            assert!(out.sections.is_empty(), "v2 sections empty");
            assert_eq!(route_of(&out), want_route, "root route survives v2");
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Debug, Deserialize)]
struct RefreshOut {
    requests: Vec<String>,
    snapshot: Option<String>,
    error: Option<String>,
    viewer: Option<String>,
    cache: String,
}
const FETCHED: u64 = 1_700_000_099;
fn refresh_node(
    name: &str,
    pushed: &str,
    desc: Option<&str>,
    private: bool,
    fork: bool,
    archived: bool,
) -> serde_json::Value {
    serde_json::json!({"nameWithOwner": name, "url": format!("https://github.com/{name}"), "description": desc, "isPrivate": private, "isFork": fork, "pushedAt": pushed, "isArchived": archived})
}
fn refresh_page(
    nodes: Vec<serde_json::Value>,
    has_next: bool,
    cursor: Option<&str>,
    org: bool,
) -> String {
    let conn = serde_json::json!({"nodes": nodes, "pageInfo": {"hasNextPage": has_next, "endCursor": cursor}});
    serde_json::to_string(&serde_json::json!({"data": {(if org { "organization" } else { "viewer" }): {"repositories": conn}}})).expect("page json")
}
fn refresh_pr_node(name: &str, number: u64) -> serde_json::Value {
    serde_json::json!({"number": number, "title": "Work", "url": format!("https://github.com/{name}/pull/{number}"), "isDraft": false, "headRefName": "work", "updatedAt": "2026-01-02T00:00:00Z", "reviewDecision": "APPROVED", "repository": {"nameWithOwner": name}, "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}})
}
fn refresh_descriptor(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).expect("request body parses");
    let (q, after) = (
        v["query"].as_str().expect("query"),
        v["variables"]["after"].as_str().unwrap_or("-"),
    );
    if q.contains("reviewRequested") {
        "prs".into()
    } else if let Some(org) = v["variables"]["org"].as_str() {
        format!("org {org}:{after}")
    } else if q.contains("viewer { login }") {
        "viewer".into()
    } else {
        format!("owner:{after}")
    }
}
#[tear_pbt::test]
fn blood_github_refresh_drives_real_machine() {
    property((gens::tuple((gens::usize_range(0..=1usize), gens::usize_range(0..=2usize), gens::bool(), gens::usize_range(0..=4usize))), gens::tuple((gens::bool(), gens::bool(), gens::bool()))),
        |_cx, ((login_pick, prev_pick, org_pick, fail), (alpha_private, beta_fork, dup_fork))| {
            let login = ["ada", "octocat"][login_pick];
            let has_org = org_pick || fail == 3;
            let orgs: Vec<&str> = if has_org { vec!["acme"] } else { vec![] };
            let prev_snapshot: Option<Snapshot> = if prev_pick == 2 { None } else {
                let who = if prev_pick == 1 { "other" } else { login };
                Some(Snapshot { version: 1, login: who.to_string(), fetched_at: 1_700_000_000, repos: vec![repo(NAMES[0], Some("prev"), false, false, Some("2025-01-01T00:00:00Z"))], prs: PrGroups { review_requested: vec![], mine: vec![], assigned: vec![] } })
            };
            let previous = prev_snapshot.as_ref().map(|s| serde_json::to_string(s).expect("prev json")).unwrap_or_default();
            let viewer_reply = if fail == 1 { "not json".to_string() } else { serde_json::json!({"data": {"viewer": {"login": login}}}).to_string() };
            let owner1 = refresh_page(vec![refresh_node(NAMES[0], "2026-01-01T00:00:00Z", Some("first"), alpha_private, false, false), refresh_node("acme/old", "2026-04-01T00:00:00Z", None, false, false, true)], true, Some("v1"), false);
            let owner2 = if fail == 2 { "{}".to_string() } else { refresh_page(vec![refresh_node(NAMES[1], "2026-03-01T00:00:00Z", None, false, beta_fork, false), refresh_node(NAMES[0], "2026-12-01T00:00:00Z", Some("dup"), false, dup_fork, false)], false, None, false) };
            let mut replies = vec![viewer_reply, owner1, owner2];
            if has_org {
                replies.push(if fail == 3 { "{\"data\":{\"organization\":null}}".to_string() } else { refresh_page(vec![refresh_node(NAMES[2], "2026-02-01T00:00:00Z", None, false, false, false)], true, Some("o1"), true) });
                if fail != 3 { replies.push(refresh_page(vec![], false, None, true)); }
            }
            if fail != 1 && fail != 2 && fail != 3 {
                replies.push(if fail == 4 { "{\"data\":{\"reviewRequested\":{\"nodes\":[]},\"mine\":{\"nodes\":[]}}}".to_string() } else { serde_json::json!({"data": {"reviewRequested": {"nodes": [refresh_pr_node(NAMES[0], 2)]}, "mine": {"nodes": [refresh_pr_node(NAMES[0], 2), refresh_pr_node(NAMES[0], 7)]}, "assigned": {"nodes": [refresh_pr_node(NAMES[0], 7), refresh_pr_node(NAMES[1], 5)]}}}).to_string() });
            }
            let authenticated: Option<&str> = if fail == 1 { None } else { Some(login) };
            let want_cache = if fail == 0 { "Save" } else if let (Some(who), Some(prev)) = (authenticated, &prev_snapshot) { if who != prev.login { "Remove" } else { "Keep" } } else { "Keep" };
            let want_error: Option<&str> = match fail { 0 => None, 3 => Some("OrgUnavailable(acme)"), _ => Some("Decode") };
            let mut want_reqs: Vec<String> = vec!["viewer".into()];
            if fail != 1 { want_reqs.extend(["owner:-".to_string(), "owner:v1".to_string()]); }
            if has_org && fail != 1 && fail != 2 { want_reqs.push("org acme:-".into()); if fail != 3 { want_reqs.push("org acme:o1".into()); } }
            if fail == 0 || fail == 4 { want_reqs.push("prs".into()); }
            let mut d = Driver::open().expect("open driver");
            let out: RefreshOut = d.request(serde_json::json!({"event": "github-refresh", "orgs": orgs, "replies": replies, "previous": previous, "fetched_at": FETCHED})).expect("github-refresh driver request");
            assert_eq!(out.requests.iter().map(|b| refresh_descriptor(b)).collect::<Vec<_>>(), want_reqs, "real request sequence with cursors/org");
            assert_eq!((out.viewer.as_deref(), out.error.as_deref(), out.cache.as_str()), (authenticated, want_error, want_cache), "viewer/error/cache action");
            if fail == 0 {
                let snap: Snapshot = serde_json::from_str(out.snapshot.as_deref().expect("published snapshot")).expect("published parses");
                assert_eq!((snap.version, snap.login.as_str(), snap.fetched_at), (1, login, FETCHED), "published identity");
                let want_names: Vec<&str> = if has_org { vec![NAMES[1], NAMES[2], NAMES[0]] } else { vec![NAMES[1], NAMES[0]] };
                assert_eq!(snap.repos.iter().map(|r| r.name_with_owner.as_str()).collect::<Vec<_>>(), want_names, "deduped sorted repos, archived hidden");
                let alpha = snap.repos.iter().find(|r| r.name_with_owner == NAMES[0]).expect("alpha");
                assert_eq!((alpha.private, alpha.fork, alpha.description.as_deref(), alpha.pushed_at.as_deref()), (alpha_private, false, Some("first"), Some("2026-01-01T00:00:00Z")), "first alpha occurrence wins over later dup");
                assert_eq!(snap.repos.iter().find(|r| r.name_with_owner == NAMES[1]).expect("beta").fork, beta_fork, "beta fork flag");
                let keys = |g: &[Pr]| g.iter().map(|p| format!("{}#{}", p.repo, p.number)).collect::<Vec<_>>();
                assert_eq!((keys(&snap.prs.review_requested), keys(&snap.prs.mine), keys(&snap.prs.assigned)), (vec!["acme/alpha#2".to_string()], vec!["acme/alpha#7".to_string()], vec!["acme/beta#5".to_string()]), "PR first-group merge");
            } else if want_cache == "Remove" || prev_snapshot.is_none() {
                assert_eq!(out.snapshot, None, "no publication on remove or without previous");
            } else {
                let kept: Snapshot = serde_json::from_str(out.snapshot.as_deref().expect("retained")).expect("retained parses");
                assert_eq!(Some(kept), prev_snapshot, "previous retained, no partial publication");
            }
        })
    .runs(40).slow_case_ms(Some(10_000)).total_generation_timeout_ms(Some(120_000)).check();
}
