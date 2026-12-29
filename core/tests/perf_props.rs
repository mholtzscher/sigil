mod support;
use sigil_core::*;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tear_pbt::prelude::*;

type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Queue {
    jobs: Mutex<Vec<Job>>,
    wakes: Mutex<usize>,
}
impl Services for Queue {
    fn spawn(&self, job: Job) {
        self.jobs.lock().unwrap().push(job);
    }
    fn wake(&self) {
        *self.wakes.lock().unwrap() += 1;
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

#[tear_pbt::test]
fn latest_skips_stale_work() {
    let burst = gens::tuple((
        gens::vec(gens::constant_from([false, true]), 1..=10),
        gens::constant_from([false, true]),
    ));
    property(burst, |_, (cancellations, reverse)| {
        let queue = Arc::new(Queue::default());
        let host = Registry::new(vec![], queue.clone())
            .unwrap()
            .host(PluginId("p"));
        let latest = host.latest();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let mut current = None;
        for (id, cancel) in cancellations.into_iter().enumerate() {
            let log = ran.clone();
            latest.request(move || {
                log.lock().unwrap().push(id);
                id
            });
            current = Some(id);
            if cancel {
                latest.cancel();
                current = None;
            }
        }
        let mut jobs = std::mem::take(&mut *queue.jobs.lock().unwrap());
        if reverse {
            jobs.reverse();
        }
        for job in jobs {
            job();
        }
        assert_eq!(
            *ran.lock().unwrap(),
            current.as_slice(),
            "only current work runs"
        );
        assert_eq!(latest.take(), current, "latest result");
        assert_eq!(
            *queue.wakes.lock().unwrap(),
            current.as_slice().len(),
            "wake on delivery"
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn shared_scores_follow_history() {
    let step = gens::tuple((
        gens::constant_from(["", "a", "b"]),
        gens::usize_range(0..=180),
    ));
    property(gens::vec(step, 1..=20), |_, steps| {
        let dir = support::tempdir().unwrap();
        let mut history = Frecency::load(dir.path().join("history"));
        let mut previous = history.snapshot_shared(0);
        let mut first_now = 0;
        for (key, time) in steps {
            let now = time as u64;
            let reuse = key.is_empty() && first_now / 60 == now / 60;
            if !reuse {
                first_now = now;
            }
            if !key.is_empty() {
                history.record(
                    &ItemRef {
                        plugin: PluginId("p"),
                        key: key.into(),
                    },
                    None,
                    now,
                );
            }
            let scores = history.snapshot_shared(now);
            assert_eq!(Arc::ptr_eq(&previous, &scores), reuse, "cache lifetime");
            assert_eq!(*scores, history.snapshot(first_now), "minute scores");
            assert!(
                Arc::ptr_eq(&scores, &history.snapshot_shared(now - now % 60)),
                "same minute"
            );
            previous = scores;
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn shared_scores_preserve_same_minute_recency() {
    let dir = support::tempdir().unwrap();
    let mut history = Frecency::load(dir.path().join("history"));
    let older = ItemRef {
        plugin: PluginId("p"),
        key: "a".into(),
    };
    let newer = ItemRef {
        plugin: PluginId("p"),
        key: "z".into(),
    };
    history.record(&older, None, 121);
    history.snapshot_shared(121);
    history.record(&newer, None, 135);
    let scores = history.snapshot_shared(140);
    assert!(scores.usage(&newer) > scores.usage(&older));
}
