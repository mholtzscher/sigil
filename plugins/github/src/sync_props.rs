use crate::{
    Error, Snapshot,
    sync::State,
    tests::{TOKEN, Trial, plugin},
};
use std::{fs, sync::atomic::Ordering, time::Duration};
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn merge_and_page_limit() {
    property(gens::usize_range(1..=65), |_, pages| {
        let t = Trial::new(pages, Some(TOKEN));
        t.queue.settle();
        let n = pages.min(50);
        assert_eq!(t.fake.calls.load(Ordering::Relaxed), 2 * n + 2);
        let State::Ready {
            snapshot,
            error: None,
        } = &*t.plugin.0.state()
        else {
            panic!("expected snapshot")
        };
        let data = fs::read_to_string(t.host.cache_dir().join("catalog.json")).unwrap();
        assert!(!data.contains(TOKEN));
        assert_eq!(serde_json::from_str::<Snapshot>(&data).unwrap(), **snapshot);
        assert_eq!(snapshot.version, 1);
        assert_eq!(snapshot.login, "viewer");
        assert_eq!(snapshot.repos.len(), n + 1);
        for (r, i) in snapshot.repos.iter().zip((0..=n).rev()) {
            assert_eq!(r.name_with_owner, format!("org/app{i}"));
        }
        let prs = &snapshot.prs;
        for (i, group) in [&prs.review_requested, &prs.mine, &prs.assigned]
            .into_iter()
            .enumerate()
        {
            assert_eq!(group.len(), 1);
            assert_eq!(group[0].number, (pages + i) as u64);
        }
    })
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn single_flight_and_failed_refresh() {
    property(
        (gens::usize_range(1..=12), gens::usize_range(1..=6)),
        |_, (opens, fail)| {
            let t = Trial::new(2, Some(TOKEN));
            for _ in 0..opens {
                t.open("repos");
            }
            assert_eq!(t.queue.jobs.lock().unwrap().len(), 1);
            t.queue.settle();
            for _ in 0..opens {
                t.open("prs");
            }
            assert!(t.queue.jobs.lock().unwrap().is_empty());
            let path = t.host.cache_dir().join("catalog.json");
            let before = fs::read(&path).unwrap();
            t.fake.fail_at.store(6 + fail, Ordering::Relaxed);
            t.queue.tick();
            for _ in 0..opens {
                t.plugin.0.refresh(&t.host, Duration::ZERO)
            }
            assert_eq!(t.queue.jobs.lock().unwrap().len(), 1);
            t.queue.settle();
            assert_eq!(t.fake.calls.load(Ordering::Relaxed), 6 + fail);
            let State::Ready {
                snapshot,
                error: Some(Error::Network),
            } = &*t.plugin.0.state()
            else {
                panic!("expected previous snapshot")
            };
            assert_eq!(
                **snapshot,
                serde_json::from_slice::<Snapshot>(&before).unwrap()
            );
            assert_eq!(fs::read(path).unwrap(), before);
            t.queue.tick();
            t.queue.settle();
            assert!(matches!(
                t.plugin.0.state().as_ref(),
                State::Ready { error: None, .. }
            ));
        },
    )
    .runs(16)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn replacement_interrupts_requests() {
    property(gens::usize_range(1..=8), |_, at| {
        let t = Trial::new(3, Some(TOKEN));
        let registry = t.registry.clone();
        let next = plugin(t.fake.clone(), None);
        *t.fake.interrupt.lock().unwrap() =
            Some((at, Box::new(move || registry.replace(next).unwrap())));
        t.queue.settle();
        t.queue.tick();
        t.queue.settle();
        assert_eq!(t.fake.calls.load(Ordering::Relaxed), at);
        assert!(!t.host.cache_dir().join("catalog.json").exists());

        assert!(t.queue.timers.lock().unwrap().is_empty());
    })
    .runs(24)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn recent_survives_replacement() {
    property(gens::usize_range(1..=65), |_, n| {
        let t = Trial::new(1, Some(TOKEN));
        t.queue.settle();
        for i in 0..n {
            t.plugin.0.record_open(&t.host, &format!("org/app{i}"))
        }
        t.plugin.0.record_open(&t.host, "org/app0");
        let next = plugin(t.fake.clone(), Some(TOKEN));
        t.registry.replace(next.clone()).unwrap();
        // Exercise both orders: replacement load first, or old writes first.
        if n % 2 == 1 {
            let load = t.queue.jobs.lock().unwrap().pop_back().unwrap();
            load();
            assert_eq!(next.0.recent()[0], "org/app0");
        }
        t.queue.settle();
        let names = next.0.recent();
        let bytes = fs::read(t.host.data_dir().join("recent.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Vec<String>>(&bytes).unwrap(),
            *names
        );
        assert_eq!(names.len(), n.min(50));
        assert_eq!(names[0], "org/app0");
        for (i, name) in names.iter().enumerate().skip(1) {
            assert_eq!(name, &format!("org/app{}", n - i))
        }
    })
    .runs(16)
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
