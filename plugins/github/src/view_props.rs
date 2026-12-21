use super::*;
use crate::{
    Error, PrGroups, Provider, RepoPage, Settings,
    tests::{Target, Trial, actions, payload, sections, tags},
};

use std::{collections::HashSet, fs, sync::Mutex};
use tear_pbt::prelude::*;

// Collisions go through Sync's normal deduplication before reaching either picker.
const NAMES: [&str; 6] = ["a/app", "b/app", "a/api", "b/api", "org/AppKit", "org/map"];
fn query() -> Gen<&'static str> {
    gens::constant_from([
        "", " \t", "a", "APP", " ap ", "Api", "b/", "ORG", "Kit", "map", "#1", "#2", "FIX", "café",
        "東京", "topic", "patch", "absent",
    ])
}
fn errors() -> Gen<Error> {
    gens::constant_from([
        Error::Network,
        Error::Unauthorized,
        Error::OrgUnavailable("team".into()),
        Error::RateLimited,
        Error::Http(503),
        Error::Decode,
    ])
}

#[derive(Default)]
struct Source {
    repos: Vec<Repo>,
    prs: PrGroups,
    failure: Mutex<Option<Error>>,
}
impl Provider for Source {
    fn viewer(&self) -> Result<String, Error> {
        self.failure
            .lock()
            .unwrap()
            .clone()
            .map_or_else(|| Ok("viewer".into()), Err)
    }
    fn viewer_repos(&self, _: Option<&str>) -> Result<RepoPage, Error> {
        Ok(RepoPage {
            repos: self.repos.clone(),
            next: None,
        })
    }
    fn org_repos(&self, _: &str, _: Option<&str>) -> Result<RepoPage, Error> {
        unreachable!()
    }
    fn pull_requests(&self) -> Result<PrGroups, Error> {
        Ok(self.prs.clone())
    }
}

fn start(t: &Trial, source: Arc<Source>) -> Arc<Sync> {
    let sync = Arc::new(Sync::new(&Settings::default(), source, true));
    sync.start(&t.host);
    sync
}
fn ready(sync: &Sync) -> Arc<Snapshot> {
    let State::Ready {
        snapshot,
        error: None,
    } = &*sync.state()
    else {
        panic!("expected fresh snapshot")
    };
    snapshot.clone()
}
fn search<'a>(view: &'a mut dyn View, q: &str) -> &'a [Section] {
    view.set_query(q);
    let before = format!("{:?}", view.screen());
    view.set_query(q);
    assert_eq!(view.initial_query(), q);
    assert!(!view.poll());
    assert_eq!(before, format!("{:?}", view.screen()));
    sections(view)
}
fn titles(sections: &[Section]) -> Vec<&str> {
    sections
        .iter()
        .map(|s| s.title.as_deref().unwrap())
        .collect()
}

fn perform(view: &mut dyn View, item: &Item, t: &Trial) -> Vec<Effect> {
    let Outcome::Done(effects) = view.perform(payload(item), &t.host) else {
        panic!("expected done")
    };
    effects
}
fn pattern(q: &str) -> Pattern {
    // Nucleo is the scoring oracle; keep this configuration in sync with view.rs's scorer.
    Pattern::new(
        q.trim(),
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    )
}

#[tear_pbt::test]
fn repository_results_and_opens() {
    let repo = gens::tuple((
        gens::constant_from(NAMES),
        gens::constant_from([None, Some("café"), Some("app")]),
        gens::bool(),
        gens::bool(),
    ));
    property(
        (
            gens::vec(repo, 0..=10),
            gens::vec(gens::usize_range(0..=6), 0..=9),
            query(),
        ),
        |cx, (rows, history, q)| {
            let t = Trial::new(1, None);
            let mut recent = Vec::new();
            for i in history {
                let name = NAMES.get(i).unwrap_or(&"gone/app").to_string();
                if !recent.contains(&name) {
                    recent.push(name);
                }
            }
            fs::write(
                t.host.data_dir().join("recent.json"),
                serde_json::to_vec(&recent).unwrap(),
            )
            .unwrap();
            let source = Source {
                repos: rows
                    .into_iter()
                    .map(|(name, desc, private, fork)| Repo {
                        name_with_owner: name.into(),
                        url: format!("https://github.com/{name}"),
                        description: desc.map(String::from),
                        private,
                        fork,
                        pushed_at: None,
                    })
                    .collect(),
                ..Default::default()
            };
            let sync = start(&t, Arc::new(source));
            t.queue.settle();
            let snapshot = ready(&sync);
            let mut view = repos(sync.clone(), t.host.clone(), q);
            assert_eq!(view.title(), "Search Repositories");
            assert_eq!(view.initial_query(), q);
            let mut pr_view = prs(sync.clone(), t.host.clone(), "");
            let names: Vec<_> = snapshot
                .repos
                .iter()
                .map(|r| r.name_with_owner.as_str())
                .collect();
            let opened: Vec<_> = recent
                .iter()
                .map(String::as_str)
                .filter(|n| names.contains(n))
                .collect();
            if !opened.is_empty() {
                cx.collect("recent");
            }
            if opened.len() < recent.len() {
                cx.collect("stale");
            }
            let rank = |name: &str| opened.iter().position(|n| *n == name).unwrap_or(usize::MAX);
            for term in ["", q, " APP ", " \t"] {
                let screen = search(&mut *view, term);
                let items: Vec<_> = screen.iter().flat_map(|s| &s.items).collect();
                let keys: Vec<_> = items.iter().map(|i| i.key.as_str()).collect();
                if term.trim().is_empty() {
                    let others = names
                        .iter()
                        .copied()
                        .filter(|n| !opened.contains(n))
                        .collect::<Vec<_>>();
                    let mut groups = vec![];
                    if !opened.is_empty() {
                        groups.push("Recent");
                        assert_eq!(screen[0].items.len(), opened.len());
                    }
                    if !others.is_empty() {
                        groups.push("Repositories");
                    }
                    assert_eq!(titles(screen), groups);
                    assert_eq!(keys, [opened.clone(), others].concat());
                } else {
                    let hits =
                        pattern(term).match_list(names.iter().copied(), &mut Matcher::default());
                    assert_eq!(keys.len(), hits.len());
                    assert_eq!(
                        titles(screen),
                        if hits.is_empty() {
                            vec![]
                        } else {
                            vec!["Results"]
                        }
                    );
                    let scores: HashMap<_, _> = hits.into_iter().collect();
                    assert!(keys.iter().all(|key| scores.contains_key(key)));
                    assert!(
                        keys.iter()
                            .map(|key| (Reverse(scores[key]), rank(key)))
                            .is_sorted()
                    );
                    if keys
                        .windows(2)
                        .any(|w| scores[w[0]] == scores[w[1]] && rank(w[0]) != rank(w[1]))
                    {
                        cx.collect("recency tie");
                    }
                }
                for item in items {
                    let r = snapshot
                        .repos
                        .iter()
                        .find(|r| r.name_with_owner == item.key.as_str())
                        .unwrap();
                    let name = &r.name_with_owner;
                    assert_eq!(&item.title, name);
                    assert_eq!(item.subtitle, r.description);
                    assert!(matches!(item.icon, Icon::Symbol("repo")));
                    assert_eq!(
                        tags(item),
                        [r.private.then_some("Private"), r.fork.then_some("Fork")]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>()
                    );
                    actions(
                        item,
                        &[
                            ("Open in Browser", Target::Callback(&format!("open:{name}"))),
                            ("Copy URL", Target::Copy(&r.url)),
                            (
                                "Copy Clone Command",
                                Target::Copy(&format!("git clone https://github.com/{name}.git")),
                            ),
                            (
                                "Open Pull Requests",
                                Target::Open(&format!("{}/pulls", r.url)),
                            ),
                            ("Open Issues", Target::Open(&format!("{}/issues", r.url))),
                            ("Open Actions", Target::Open(&format!("{}/actions", r.url))),
                        ],
                    );
                }
            }
            for r in &snapshot.repos {
                let item = sections(&*view)
                    .iter()
                    .flat_map(|s| &s.items)
                    .find(|i| i.title == r.name_with_owner)
                    .unwrap()
                    .clone();
                let effects = perform(&mut *view, &item, &t);
                assert!(matches!(&effects[..],[Effect::OpenUrl(url)] if url==&r.url));
                assert_eq!(sync.recent().first(), Some(&r.name_with_owner));
                assert!(view.poll());
                assert!(!pr_view.poll());
                let screen = search(&mut *view, "");
                assert_eq!(screen[0].title.as_deref(), Some("Recent"));
                assert_eq!(screen[0].items[0].title, r.name_with_owner);
            }
        },
    )
    .cover("recent", 5.0)
    .cover("stale", 5.0)
    .cover("recency tie", 1.0)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn pull_request_groups_and_actions() {
    let row = gens::tuple((
        gens::usize_range(0..=2),
        gens::constant_from(NAMES),
        gens::usize_range(1..=3),
        gens::constant_from(["Fix", "Fix café", "東京", "App"]),
        gens::constant_from(["topic", "patch", "topic/東京"]),
        gens::bool(),
        gens::constant_from([
            Checks::None,
            Checks::Passing,
            Checks::Failing,
            Checks::Pending,
        ]),
        gens::constant_from([
            Review::None,
            Review::Approved,
            Review::ChangesRequested,
            Review::Required,
        ]),
    ));
    property((gens::vec(row, 0..=10), query()), |cx, (rows, q)| {
        let t = Trial::new(1, None);
        let mut source = Source::default();

        let mut seen = HashSet::new();
        for (group, repo, n, title, branch, draft, checks, review) in rows {
            if !seen.insert(title) {
                cx.collect("same title");
            }
            let group = match group {
                0 => &mut source.prs.review_requested,
                1 => &mut source.prs.mine,
                _ => &mut source.prs.assigned,
            };
            group.push(Pr {
                repo: repo.into(),
                number: n as u64,
                url: format!("https://github.com/{repo}/pull/{n}"),
                title: title.into(),
                branch: branch.into(),
                draft,
                checks,
                review,
                updated_at: String::new(),
            });
        }
        let sync = start(&t, Arc::new(source));
        t.queue.settle();
        let snapshot = ready(&sync);
        let mut view = prs(sync, t.host.clone(), q);
        assert_eq!(view.title(), "Pull Requests");
        assert_eq!(view.initial_query(), q);
        let groups = &snapshot.prs;
        let mut matcher = Matcher::default();
        for term in [q, "", "#1", "FIX", "topic", "APP", " 東京 "] {
            let screen = search(&mut *view, term);
            if screen.len() == 3 {
                cx.collect("three groups");
            }
            let pattern = pattern(term);
            let mut sections = screen.iter();
            for (name, group) in [
                ("Review Requested", &groups.review_requested),
                ("Created by Me", &groups.mine),
                ("Assigned to Me", &groups.assigned),
            ] {
                // Ask nucleo for each row's best matching field, independently of the picker.
                let mut hits = HashMap::new();
                for (index, p) in group.iter().enumerate() {
                    let number = format!("#{}", p.number);
                    let fields = [number.as_str(), &p.title, &p.repo, &p.branch];
                    if let Some((_, score)) = pattern.match_list(fields, &mut matcher).first() {
                        hits.insert(format!("{}{number}", p.repo), (Reverse(*score), index));
                    }
                }
                if hits.is_empty() {
                    continue;
                }
                let section = sections.next().expect("missing group");
                assert_eq!(section.title.as_deref(), Some(name));
                assert_eq!(section.items.len(), hits.len());
                assert!(
                    section
                        .items
                        .iter()
                        .map(|i| hits[i.key.as_str()])
                        .is_sorted()
                );
                for item in &section.items {
                    let p = &group[hits[item.key.as_str()].1];
                    assert_eq!(item.title, format!("#{} {}", p.number, p.title));
                    assert_eq!(item.subtitle, Some(format!("{} · {}", p.repo, p.branch)));
                    assert!(matches!(item.icon, Icon::Symbol("pull-request")));
                    let mut expected = vec![];
                    match p.checks {
                        Checks::None => (),
                        Checks::Passing => expected.push("✓"),
                        Checks::Failing => expected.push("✗"),
                        Checks::Pending => expected.push("●"),
                    }
                    match p.review {
                        Review::None => (),
                        Review::Approved => expected.push("Approved"),
                        Review::ChangesRequested => expected.push("Changes requested"),
                        Review::Required => expected.push("Review required"),
                    }
                    if p.draft {
                        expected.push("Draft");
                    }
                    assert_eq!(tags(item), expected);
                    actions(
                        item,
                        &[
                            ("Open in Browser", Target::Open(&p.url)),
                            ("Copy URL", Target::Copy(&p.url)),
                            ("Copy Branch", Target::Copy(&p.branch)),
                            (
                                "Copy Checkout Command",
                                Target::Copy(&format!("gh pr checkout {} -R {}", p.number, p.repo)),
                            ),
                        ],
                    );
                }
            }
            assert!(sections.next().is_none());
        }
    })
    .cover("three groups", 5.0)
    .cover("same title", 10.0)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn status(
    view: &mut dyn View,
    q: &str,
    key: &str,
    title: &str,
    expected: &[(&str, Target<'_>)],
) -> Item {
    let screen = search(view, q);
    assert_eq!(screen.len(), 1);
    assert!(screen[0].title.is_none());
    assert_eq!(screen[0].items.len(), 1);
    let item = &screen[0].items[0];
    assert_eq!(item.key.as_str(), key);
    assert_eq!(item.title, title);
    actions(item, expected);
    item.clone()
}

#[tear_pbt::test]
fn status_poll_and_retry() {
    property(
        (errors(), query(), gens::bool()),
        |cx, (error, q, is_repo)| {
            let t = Trial::new(1, None);
            let open = if is_repo {
                cx.collect("repos");
                repos
            } else {
                cx.collect("prs");
                prs
            };
            let mut disabled = open(t.plugin.0.clone(), t.host.clone(), "");
            status(
                &mut *disabled,
                q,
                "token",
                "Add a GitHub token",
                &[("Open Settings", Target::Settings)],
            );
            let mut source = Source::default();
            source.repos.push(Repo {
                name_with_owner: "a/app".into(),
                url: "https://github.com/a/app".into(),
                description: None,
                private: false,
                fork: false,
                pushed_at: None,
            });
            source.prs.mine.push(Pr {
                repo: "a/app".into(),
                number: 1,
                title: "Fix".into(),
                url: "https://github.com/a/app/pull/1".into(),
                branch: "patch".into(),
                draft: false,
                checks: Checks::None,
                review: Review::None,
                updated_at: String::new(),
            });
            let source = Arc::new(source);
            *source.failure.lock().unwrap() = Some(error.clone());
            let sync = start(&t, source.clone());
            let mut view = open(sync.clone(), t.host.clone(), "");
            let loading = status(
                &mut *view,
                q,
                "loading",
                "Loading from GitHub…",
                &[("", Target::Callback(""))],
            );
            assert!(perform(&mut *view, &loading, &t).is_empty());
            assert_eq!(t.queue.jobs.lock().unwrap().len(), 1);
            t.queue.settle();
            assert!(view.poll());
            let mut expected = vec![("Retry", Target::Callback("retry"))];
            if matches!(error, Error::OrgUnavailable(_)) {
                expected.push(("Open Settings", Target::Settings));
            }
            let retry = status(&mut *view, q, "error", &error.to_string(), &expected);
            *source.failure.lock().unwrap() = None;
            assert!(perform(&mut *view, &retry, &t).is_empty());
            assert!(view.poll());
            status(
                &mut *view,
                q,
                "loading",
                "Loading from GitHub…",
                &[("", Target::Callback(""))],
            );
            t.queue.settle();
            assert!(view.poll());
            let data = search(&mut *view, "");
            assert_eq!(data.len(), 1);
            let before = format!("{data:?}");
            *source.failure.lock().unwrap() = Some(error.clone());
            sync.refresh(&t.host, Duration::ZERO);
            assert!(!view.poll());
            t.queue.settle();
            assert!(view.poll());
            if error == Error::Unauthorized {
                cx.collect("revoked");
                status(&mut *view, "", "error", &error.to_string(), &expected);
            } else {
                cx.collect("stale snapshot");
                let screen = search(&mut *view, "");
                assert_eq!(format!("{:?}", &screen[1..]), before);
                assert!(screen[0].title.is_none());
                assert_eq!(screen[0].items.len(), 1);
                let item = screen[0].items[0].clone();
                assert_eq!(item.title, format!("Couldn't refresh: {error}"));
                assert_eq!(item.key.as_str(), "error");
                actions(&item, &expected);
                *source.failure.lock().unwrap() = None;
                assert!(perform(&mut *view, &item, &t).is_empty());
                assert!(!view.poll());
                t.queue.settle();
                assert!(view.poll());
                assert_eq!(format!("{:?}", search(&mut *view, "")), before);
            }
        },
    )
    .cover("repos", 15.0)
    .cover("prs", 15.0)
    .cover("revoked", 2.0)
    .cover("stale snapshot", 30.0)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn large_catalog_ranking() {
    property(
        (
            gens::usize_range(210..=260),
            gens::vec(gens::usize_range(0..=260), 0..=50),
            gens::constant_from(["org", "APP", "app1", " 2 ", "absent"]),
            gens::usize_range(301..=310),
        ),
        |_, (count, history, q, late)| {
            let t = Trial::new(1, None);
            let name = |i: usize| {
                format!(
                    "org/{}{i}",
                    if i.is_multiple_of(3) { "app" } else { "myapp" }
                )
            };
            let mut seen = HashSet::new();
            let recent: Vec<_> = history
                .into_iter()
                .filter(|i| seen.insert(*i))
                .map(name)
                .collect();
            fs::write(
                t.host.data_dir().join("recent.json"),
                serde_json::to_vec(&recent).unwrap(),
            )
            .unwrap();
            let source = Source {
                repos: (0..count)
                    .map(|i| crate::tests::repo(name(i), None))
                    .collect(),
                prs: PrGroups {
                    review_requested: (1..=100).map(crate::tests::pr).collect(),
                    mine: (101..=count as u64 + 100).map(crate::tests::pr).collect(),
                    assigned: vec![crate::tests::pr(399)],
                },
                ..Default::default()
            };
            let sync = start(&t, Arc::new(source));
            t.queue.settle();
            let snapshot = ready(&sync);
            let mut view = repos(sync.clone(), t.host.clone(), "");
            let mut names: Vec<_> = snapshot
                .repos
                .iter()
                .map(|r| r.name_with_owner.as_str())
                .collect();
            // Stable sorts: catalog order breaks recency ties, then nucleo ranks by score.
            names.sort_by_key(|n| recent.iter().position(|r| r == n).unwrap_or(usize::MAX));
            for term in ["", "app", q] {
                view.set_query(term);
                let keys: Vec<_> = sections(&*view)
                    .iter()
                    .flat_map(|s| &s.items)
                    .map(|i| i.key.as_str())
                    .collect();
                assert!(keys.len() <= 200, "repository row limit");
                let hits = pattern(term).match_list(names.iter().copied(), &mut Matcher::default());
                let expected: Vec<_> = hits.iter().take(200).map(|&(name, _)| name).collect();
                assert_eq!(keys, expected, "repository ranking for {term:?}");
            }
            let mut view = prs(sync, t.host.clone(), "");
            for term in ["", "org", "#3", &format!("#{late}")] {
                view.set_query(term);
                let screen = sections(&*view);
                let mut expected = Vec::new();
                for (title, numbers) in [
                    ("Review Requested", 1..=100),
                    ("Created by Me", 101..=count + 100),
                    ("Assigned to Me", 399..=399),
                ] {
                    // Only the number matches '#' queries; all rows tie for empty and org.
                    let keys = numbers.map(|n| format!("org/app0#{n}"));
                    let hits = pattern(term).match_list(keys, &mut Matcher::default());
                    expected.extend(hits.into_iter().map(|(key, _)| (title, key)));
                }
                expected.truncate(200);
                let mut groups = expected.chunk_by(|a, b| a.0 == b.0);
                for section in screen {
                    let group = groups.next().expect("unexpected PR section");
                    assert_eq!(section.title.as_deref(), Some(group[0].0));
                    let keys: Vec<_> = section.items.iter().map(|i| i.key.as_str()).collect();
                    let wanted: Vec<_> = group.iter().map(|(_, k)| k.as_str()).collect();
                    assert_eq!(keys, wanted, "PR ranking for {term:?}");
                }
                assert!(groups.next().is_none(), "missing PR section for {term:?}");
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
