use crate::{
    CommandId, Error, Payload, Plugin, PrGroups, Provider, RepoPage, Snapshot,
    sync::State,
    tests::{TOKEN, Trial, plugin, plugin_with_orgs, pr, repo},
};
use sigil_core::PluginId;
use std::{
    collections::HashSet,
    fs,
    sync::{Arc, Mutex, atomic::Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tear_pbt::prelude::*;

// Script per-request errors and overlapping pages.
// Archived nodes are already excluded at this boundary by GraphQl.
#[derive(Default)]
struct Feed {
    calls: usize,
    failure: Option<(usize, Error)>,
    pages: Vec<usize>,
    cursors: Vec<usize>,
    keys: Vec<usize>,
    sent: Snapshot,
}
impl Feed {
    fn check(&mut self) -> Result<(), Error> {
        self.calls += 1;
        if let Some((n, e)) = &self.failure
            && self.calls == *n
        {
            return Err(e.clone());
        }
        Ok(())
    }
    fn page(&mut self, i: usize, a: Option<&str>) -> Result<RepoPage, Error> {
        let n = self.cursors[i];
        assert!(n < self.pages[i]);
        assert_eq!(a.map(str::to_owned), (n > 0).then(|| format!("{i}:{n}")));
        self.check()?;
        self.cursors[i] += 1;
        let mut repos = self
            .keys
            .iter()
            .map(|key| {
                let id = (key + n + i) % 7;
                repo(
                    format!("source{i}/app{id}"),
                    (id > 0).then(|| format!("2026-01-0{}T00:00:00Z", id % 3 + 1)),
                )
            })
            .collect::<Vec<_>>();
        // One distinct marker per source and one overlapping viewer/org repo.
        repos.push(repo(format!("source{i}/marker"), None));
        repos.push(repo("source1/shared".into(), None));
        self.sent.repos.extend_from_slice(&repos);
        Ok(RepoPage {
            repos,
            next: (n + 1 < self.pages[i]).then(|| format!("{i}:{}", n + 1)),
        })
    }
    fn verify(&self, s: &Snapshot) {
        assert_eq!(s.version, 1);
        assert_eq!(s.login, self.sent.login);
        assert_eq!(
            self.cursors,
            self.pages.iter().map(|&n| n.min(50)).collect::<Vec<_>>()
        );
        let names = self
            .sent
            .repos
            .iter()
            .map(|r| &r.name_with_owner)
            .collect::<HashSet<_>>();
        assert_eq!(s.repos.len(), names.len());
        assert_eq!(
            s.repos
                .iter()
                .map(|r| &r.name_with_owner)
                .collect::<HashSet<_>>(),
            names
        );
        assert!(s.repos.iter().all(|r| self.sent.repos.contains(r)));
        assert!(s.repos.windows(2).all(|w| w[0].pushed_at >= w[1].pushed_at));
        let src = &self.sent.prs;
        let groups = [&src.review_requested, &src.mine, &src.assigned];
        let mut seen = HashSet::new();
        for (i, g) in [&s.prs.review_requested, &s.prs.mine, &s.prs.assigned]
            .into_iter()
            .enumerate()
        {
            for pr in g {
                assert!(seen.insert((&pr.repo, pr.number)));
                assert!(groups[i].contains(pr));
                assert!(
                    !groups[..i]
                        .iter()
                        .any(|g| g.iter().any(|p| p.repo == pr.repo && p.number == pr.number))
                );
            }
        }
        assert!(
            groups
                .into_iter()
                .flatten()
                .all(|p| seen.contains(&(&p.repo, p.number)))
        );
    }
}
#[derive(Default)]
struct Script(Mutex<Feed>);
impl Provider for Script {
    fn viewer(&self) -> Result<String, Error> {
        let mut f = self.0.lock().unwrap();
        f.check()?;
        Ok(f.sent.login.clone())
    }
    fn viewer_repos(&self, a: Option<&str>) -> Result<RepoPage, Error> {
        self.0.lock().unwrap().page(0, a)
    }
    fn org_repos(&self, org: &str, a: Option<&str>) -> Result<RepoPage, Error> {
        let i = org
            .strip_prefix("source")
            .unwrap()
            .parse::<usize>()
            .unwrap();
        assert!(i > 0);
        self.0.lock().unwrap().page(i, a)
    }
    fn pull_requests(&self) -> Result<PrGroups, Error> {
        let mut f = self.0.lock().unwrap();
        f.check()?;
        Ok(f.sent.prs.clone())
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[tear_pbt::test]
fn refresh_sequence() {
    let steps = gens::vec(
        gens::tuple((
            gens::constant_from(["repos", "prs", "timer", "retry", "run", "run"]),
            gens::usize_range(0..=10),
            gens::bool(),
            gens::constant_from([
                None,
                None,
                None,
                Some(Error::Unauthorized),
                Some(Error::Network),
                Some(Error::Decode),
                Some(Error::Http(503)),
                Some(Error::RateLimited),
                Some(Error::OrgUnavailable(String::new())),
            ]),
        )),
        1..=18,
    );
    let pages = gens::constant_from([1usize, 2, 3, 49, 50, 51, 65]);
    let keys = || gens::vec(gens::usize_range(0..=6), 0..=6);
    let cases = (
        steps,
        gens::vec(pages, 1..=4), // viewer, then zero to three organizations
        keys(),
        keys(),
        gens::constant_from(["broken", "old", "stale", "fresh", "blocked", "empty"]),
    );
    property(cases, |cx, (steps, pages, keys, ids, cache)| {
        let t = Trial::new(1, None);
        let dir = t.host.cache_dir();
        let path = dir.join("catalog.json");
        // SystemTime isn't injectable. Advance apparent age by backdating the
        // startup snapshot; leave a margin for crossing a wall-clock second.
        let seed = Snapshot {
            login: "alice".into(),
            version: if cache == "old" { 2 } else { 1 },
            fetched_at: now() - if cache == "fresh" { 1 } else { 61 },
            ..Default::default()
        };
        match cache {
            "blocked" => {
                fs::remove_dir_all(&dir).unwrap();
                fs::write(&dir, b"blocked").unwrap();
            }
            "broken" => fs::write(&path, b"{").unwrap(),
            "empty" => {}
            _ => fs::write(&path, serde_json::to_vec(&seed).unwrap()).unwrap(),
        }
        let script = Arc::new(Script::default());
        let orgs = (1..pages.len()).map(|i| format!("source{i}")).collect();
        let current = plugin_with_orgs(script.clone(), Some(TOKEN), orgs);
        let counts = pages.iter().map(|&n| n.min(50)).collect::<Vec<_>>();
        let total = 2 + counts.iter().sum::<usize>();
        t.registry.replace(current.clone()).unwrap();
        let host = t.registry.host(PluginId("github"));
        let mut startup = true;
        let mut turn = 0;
        assert_eq!(t.queue.jobs.lock().unwrap().len(), 1);
        for (action, arg, bob, error) in steps.into_iter().chain([("run", 0, false, None)]) {
            let before = fs::read(&path).ok();
            let state = current.0.state();
            let pending = t.queue.jobs.lock().unwrap().len();
            if action == "run" && pending > 0 {
                let cached = if startup {
                    matches!(cache, "fresh" | "stale").then(|| Arc::new(seed.clone()))
                } else if let State::Ready { snapshot, .. } = &*state {
                    Some(snapshot.clone())
                } else {
                    None
                };
                startup = false;
                let page_call = |i: usize| 2 + counts[..i].iter().sum::<usize>() + arg % counts[i];
                let (at, error) = match error {
                    Some(Error::OrgUnavailable(_)) if pages.len() > 1 => {
                        let i = 1 + arg % (pages.len() - 1);
                        if i > 1 && cached.is_some() {
                            cx.collect("later org failure");
                        }
                        (
                            page_call(i),
                            Some(Error::OrgUnavailable(format!("source{i}"))),
                        )
                    }
                    Some(Error::OrgUnavailable(_)) => (page_call(0), Some(Error::Network)),
                    _ if arg == 0 => (total, error),
                    _ if arg == 1 => (1, error),
                    _ => (page_call(arg % pages.len()), error),
                };
                let group = |i: usize| {
                    ids.iter()
                        .filter(|id| (*id + turn) & (1usize << i) != 0)
                        .map(|id| {
                            let mut pr = pr(1 + (*id / 2) as u64);
                            pr.repo = format!("org/app{}", id % 2);
                            pr.title = format!("{turn}:{i}");
                            pr
                        })
                        .collect()
                };
                *script.0.lock().unwrap() = Feed {
                    pages: pages.clone(),
                    cursors: vec![0; pages.len()],
                    keys: keys.clone(),
                    failure: error.clone().map(|e| (at, e)),
                    sent: Snapshot {
                        login: if bob { "bob" } else { "alice" }.into(),
                        prs: PrGroups {
                            review_requested: group(0),
                            mine: group(1),
                            assigned: group(2),
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                };
                turn += 1;
                let start = now();
                t.queue.settle();
                let f = script.0.lock().unwrap();
                assert_eq!(f.calls, if error.is_some() { at } else { total });
                let after = fs::read(&path).ok();
                match (error, &*current.0.state()) {
                    (
                        None,
                        State::Ready {
                            snapshot,
                            error: None,
                        },
                    ) => {
                        cx.collect("committed");
                        if pages.iter().any(|&n| n > 50) {
                            cx.collect("capped");
                        }
                        f.verify(snapshot);
                        assert!((start..=now()).contains(&snapshot.fetched_at));
                        if cache == "blocked" {
                            assert!(after.is_none());
                        } else {
                            let text = String::from_utf8(after.unwrap()).unwrap();
                            assert!(!text.contains(TOKEN));
                            assert_eq!(
                                serde_json::from_str::<Snapshot>(&text).unwrap(),
                                **snapshot
                            );
                        }
                    }
                    (Some(Error::Unauthorized), State::Failed(Error::Unauthorized)) => {
                        cx.collect("unauthorized");
                        assert!(after.is_none());
                    }
                    (Some(e), actual)
                        if at > 1
                            && cached.as_ref().is_some_and(|old| old.login != f.sent.login) =>
                    {
                        cx.collect("changed login");
                        assert!(
                            matches!(actual, State::Failed(got) if got == &e),
                            "old account still visible"
                        );
                        assert!(!path.exists(), "old account still on disk");
                    }
                    (Some(e), actual) if e != Error::Unauthorized => {
                        cx.collect("failed");
                        assert_eq!(before, after);
                        match (cached, actual) {
                            (
                                Some(old),
                                State::Ready {
                                    snapshot,
                                    error: Some(got),
                                },
                            ) => {
                                cx.collect("retained");
                                assert_eq!(old, *snapshot);
                                assert_eq!(&e, got);
                            }
                            (None, State::Failed(got)) => assert_eq!(&e, got),
                            _ => panic!("wrong fallback for {e}"),
                        }
                    }
                    _ => panic!("wrong refresh result"),
                }
            } else {
                let fresh = match &*state {
                    State::Ready { snapshot, .. } => {
                        now().saturating_sub(snapshot.fetched_at) <= 60
                    }
                    _ => false,
                };
                let request = match action {
                    "repos" | "prs" | "retry" => {
                        let id = if action == "prs" { "prs" } else { "repos" };
                        let mut view = current.open(&CommandId(id), host.clone()).unwrap();
                        if action == "retry" {
                            view.perform(Payload("retry".into()), &host);
                        }
                        !fresh || action == "retry"
                    }
                    "timer" if !startup => {
                        cx.collect("timer");
                        t.queue.tick();
                        true
                    }
                    _ => false,
                };
                assert_eq!(
                    t.queue.jobs.lock().unwrap().len(),
                    usize::from(pending > 0 || request)
                );
                if request && matches!(&*state, State::Failed(_)) {
                    assert!(matches!(&*current.0.state(), State::Loading));
                } else {
                    assert!(Arc::ptr_eq(&state, &current.0.state()));
                }
                assert_eq!(fs::read(&path).ok(), before);
            }
            assert_eq!(t.queue.timers.lock().unwrap().len(), usize::from(!startup));
        }
    })
    .cover("committed", 5.)
    .cover("failed", 2.)
    .cover("changed login", 1.)
    .cover("retained", 1.)
    .cover("capped", 1.)
    .cover("later org failure", 0.5)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn replacement_interrupts_requests() {
    let steps = gens::vec(
        gens::tuple((
            gens::usize_range(0..=8),
            gens::bool(),
            gens::bool(),
            gens::bool(),
        )),
        1..=6,
    );
    property(steps, |cx, steps| {
        let t = Trial::new(3, None);
        let path = t.host.cache_dir().join("catalog.json");
        for (at, warm, prs, unauthorized) in steps {
            let active = plugin(t.fake.clone(), Some(TOKEN));
            t.registry.replace(active.clone()).unwrap();
            let host = t.registry.host(PluginId("github"));
            if warm {
                t.queue.settle();
                t.queue.tick();
                cx.collect("warm");
            }

            let calls = t.fake.calls.load(Ordering::Relaxed);
            let next = plugin(t.fake.clone(), None);
            let registry = t.registry.clone();
            let disabled = next.clone();
            let catalog = path.clone();
            let replace = move || {
                registry.replace(disabled).unwrap();
                fs::write(catalog, b"replacement").unwrap();
            };
            if at == 0 {
                cx.collect("queued");
                replace();
            } else {
                cx.collect("in flight");
                if unauthorized {
                    cx.collect("interrupted unauthorized");
                    t.fake.unauthorized_at.store(calls + at, Ordering::Relaxed);
                }
                *t.fake.interrupt.lock().unwrap() = Some((calls + at, Box::new(replace)));
            }
            t.queue.settle();
            let disabled_host = t.registry.host(PluginId("github"));
            assert!(matches!(&*next.0.state(), State::NoToken));
            for (p, h) in [(&active, &host), (&next, &disabled_host)] {
                let mut view = p
                    .open(&CommandId(if prs { "prs" } else { "repos" }), h.clone())
                    .unwrap();
                view.perform(Payload("retry".into()), h);
                p.0.record_open(h, "org/ignored");
            }
            if warm || at > 0 {
                t.queue.tick();
            }
            assert!(t.queue.jobs.lock().unwrap().is_empty());
            assert!(t.queue.timers.lock().unwrap().is_empty());
            assert_eq!(t.fake.calls.load(Ordering::Relaxed), calls + at);
            assert_eq!(fs::read(&path).unwrap(), b"replacement");
            assert!(matches!(&*next.0.state(), State::NoToken));
            assert!(!host.data_dir().join("recent.json").exists());
        }
    })
    .cover("warm", 10.)
    .cover("in flight", 10.)
    .cover("interrupted unauthorized", 5.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

// A saved list must contain exactly the 50 most recently seen distinct
// names. Compare positions in the event history, independent of list edits.
fn check_recent(history: &[String], names: &[String]) {
    let distinct = history.iter().collect::<HashSet<_>>();
    assert_eq!(names.len(), distinct.len().min(50));
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
    let last = |name: &String| history.iter().rposition(|n| n == name).unwrap();
    assert!(names.windows(2).all(|pair| last(&pair[0]) > last(&pair[1])));
    if let Some(tail) = names.last() {
        assert!(
            distinct
                .into_iter()
                .filter(|n| !names.contains(n))
                .all(|n| last(n) < last(tail))
        );
    }
}

#[tear_pbt::test]
fn recent_survives_replacement() {
    let steps = gens::vec(
        gens::tuple((
            gens::constant_from(["open", "open", "open", "save", "replace"]),
            gens::usize_range(0..=9),
        )),
        1..=20,
    );
    property(
        (gens::constant_from([0, 1, 48, 49, 50, 51]), steps),
        |cx, (seed, steps)| {
            let t = Trial::new(1, None);
            let path = t.host.data_dir().join("recent.json");
            let mut history = (0..seed).map(|i| format!("org/app{i}")).collect::<Vec<_>>();
            fs::write(
                &path,
                serde_json::to_vec(&history.iter().rev().collect::<Vec<_>>()).unwrap(),
            )
            .unwrap();
            let mut current = plugin(t.fake.clone(), Some(TOKEN));
            t.registry.replace(current.clone()).unwrap();
            t.queue.settle();
            let check_disk = |history: &[String]| {
                let bytes = fs::read(&path).unwrap();
                let names = serde_json::from_slice::<Vec<String>>(&bytes).unwrap();
                check_recent(history, &names);
            };
            let run = |i| {
                let job = t.queue.jobs.lock().unwrap().remove(i).unwrap();
                job();
            };
            for (action, i) in steps.into_iter().chain([("open", 0), ("replace", 0)]) {
                let host = t.registry.host(PluginId("github"));
                let pending = t.queue.jobs.lock().unwrap().len();
                match action {
                    "open" => {
                        let name = format!("org/app{}", if i < 3 { i } else { 47 + i });
                        if history.contains(&name) {
                            cx.collect("reopen");
                        }
                        current.0.record_open(&host, &name);
                        history.push(name);
                        assert_eq!(t.queue.jobs.lock().unwrap().len(), pending + 1);
                    }
                    "replace" => {
                        let next = plugin(t.fake.clone(), Some(TOKEN));
                        t.registry.replace(next.clone()).unwrap();
                        current = next;
                        // Interleave the new startup with arbitrarily ordered old saves.
                        let mut left = pending;
                        while left > 0 && left > i {
                            run(i % left);
                            check_disk(&history);
                            left -= 1;
                        }
                        if left > 0 {
                            cx.collect("overlap");
                        }
                        run(left);
                    }
                    "save" if pending > 0 => {
                        run(i % pending);
                        check_disk(&history);
                    }
                    _ => {}
                }
                let names = current.0.recent();
                if names.len() == 50 {
                    cx.collect("full");
                }
                check_recent(&history, &names);
            }
            t.queue.settle();
            check_disk(&history);
            // Drop every strong reference so reload must read the actual file.
            t.registry.replace(plugin(t.fake.clone(), None)).unwrap();
            drop(current);
            let cold = plugin(t.fake.clone(), Some(TOKEN));
            t.registry.replace(cold.clone()).unwrap();
            t.queue.settle();
            check_recent(&history, &cold.0.recent());
        },
    )
    .cover("full", 5.)
    .cover("reopen", 5.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
#[test]
fn stale_and_invalid_cache() {
    for version in [None, Some(0), Some(1), Some(2)] {
        let t = Trial::new(1, Some(TOKEN));
        let bytes = version.map_or_else(
            || b"broken".to_vec(),
            |version| {
                serde_json::to_vec(&Snapshot {
                    version,
                    ..Default::default()
                })
                .unwrap()
            },
        );
        fs::write(t.host.cache_dir().join("catalog.json"), bytes).unwrap();
        t.fake.fail_at.store(1, Ordering::Relaxed);
        t.queue.settle();
        if version == Some(1) {
            assert!(matches!(
                t.plugin.0.state().as_ref(),
                State::Ready {
                    error: Some(Error::Network),
                    ..
                }
            ));
        } else {
            assert!(matches!(
                t.plugin.0.state().as_ref(),
                State::Failed(Error::Network)
            ));
        }
        t.open("prs");
        assert_eq!(t.queue.jobs.lock().unwrap().len(), 1);
    }
}
