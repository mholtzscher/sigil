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
