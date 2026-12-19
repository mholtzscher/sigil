//! Retain hosts and release worker and search jobs in generated order.
use sigil_core::*;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("p");
type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Log {
    jobs: Mutex<Vec<Job>>,
    events: Mutex<Vec<(&'static str, usize)>>,
    effects: Mutex<Vec<String>>,
    wakes: Mutex<usize>,
}
impl Services for Log {
    fn spawn(&self, j: Job) {
        self.jobs.lock().unwrap().push(j)
    }
    fn spawn_after(&self, d: Duration, j: Job) {
        assert_eq!(d, Duration::from_secs(1));
        self.spawn(j)
    }
    fn wake(&self) {
        *self.wakes.lock().unwrap() += 1
    }
    fn emit(&self, id: PluginId, e: Vec<Effect>) {
        assert_eq!(id, ID);
        let [Effect::Hud(s)] = e.as_slice() else {
            panic!("unexpected effect")
        };
        self.effects.lock().unwrap().push(s.clone())
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
fn row(k: &str, n: usize) -> Item {
    Item::new(k, format!("x{n}"), Action::new("go", Effect::Close))
}
struct Source {
    id: PluginId,
    n: usize,
    sync: bool,
    log: Arc<Log>,
    host: OnceLock<Host>,
}
fn source(n: usize, sync: bool, log: &Arc<Log>) -> Arc<Source> {
    Arc::new(Source {
        id: match n {
            99 => PluginId("peer"),
            88 => PluginId("missing"),
            _ => ID,
        },
        n,
        sync,
        log: log.clone(),
        host: OnceLock::new(),
    })
}
impl Plugin for Source {
    fn manifest(&self) -> Manifest {
        let m = Manifest::new(self.id.0, "test");
        match self.n % 3 {
            0 => m.command(Command::view("a", "xa")),
            1 => m.command(Command::view("b", "xb")),
            _ => m,
        }
    }
    fn start(&self, h: Host) {
        self.log.events.lock().unwrap().push(("start", self.n));
        if self.sync {
            h.publish(vec![row("start", self.n)])
        }
        assert!(self.host.set(h).is_ok());
    }
    fn stop(&self) {
        // Registry drops during shrinking too. Preserve the original failure.
        if std::thread::panicking() {
            return;
        }
        self.log.events.lock().unwrap().push(("stop", self.n));
        let before = *self.log.wakes.lock().unwrap();
        self.host.get().unwrap().publish(vec![row("stop", self.n)]);
        assert_eq!(
            *self.log.wakes.lock().unwrap(),
            before,
            "still active during stop"
        )
    }
    fn suggest(&self, _: &Query) -> Vec<Item> {
        vec![row("suggest", self.n)]
    }
    fn perform(&self, _: Payload, h: &Host) -> Outcome {
        assert_eq!(h.plugin(), self.id);
        Outcome::Done(vec![Effect::Hud(self.n.to_string())])
    }
}
fn setup() -> (Registry, Arc<Log>) {
    let l = Arc::new(Log::default());
    let r = Registry::new(vec![source(0, true, &l), source(99, true, &l)], l.clone()).unwrap();
    r.start();
    (r, l)
}
fn check(r: &Registry, n: usize, key: Option<&str>) {
    let peer = PluginId("peer");
    let manifests = r.manifests();
    assert_eq!(
        manifests.iter().map(|m| m.id).collect::<Vec<_>>(),
        [ID, peer]
    );
    let mut expected = vec![
        (peer, "start", "x99".to_owned()),
        (peer, "suggest", "x99".into()),
        (peer, "command/a", "xa".into()),
        (ID, "suggest", format!("x{n}")),
    ];
    if let Some(k) = key {
        expected.push((ID, k, format!("x{n}")))
    }
    let cmds: &[CommandId] = match n % 3 {
        0 => {
            expected.push((ID, "command/a", "xa".into()));
            &[CommandId("a")]
        }
        1 => {
            expected.push((ID, "command/b", "xb".into()));
            &[CommandId("b")]
        }
        _ => &[],
    };
    assert_eq!(
        manifests[0]
            .commands
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>(),
        cmds
    );
    let hits = r.search_job(Query::new("x"), Default::default(), 20)();
    assert_eq!(hits.len(), expected.len());
    for (id, k, title) in expected {
        assert!(
            hits.iter()
                .any(|h| h.item.plugin == id && h.item.key.as_str() == k && h.data.title == title),
            "missing {id}:{k}:{title}"
        );
    }
}
fn schedule(h: &Host, delay: bool, f: impl FnOnce() + Send + 'static) {
    if delay {
        h.spawn_after(Duration::from_secs(1), f)
    } else {
        h.spawn(f)
    }
}
#[derive(Clone, Copy, Debug)]
enum Step {
    Replace(bool),
    Unknown,
    Publish,
    Queue(bool),
    Run,
    Search,
    Finish,
    Perform,
    Emit,
}
#[tear_pbt::test]
fn replacement_history() {
    use Step::*;
    let step = gens::constant_from([
        Replace(true),
        Replace(false),
        Unknown,
        Publish,
        Queue(true),
        Queue(false),
        Run,
        Search,
        Finish,
        Perform,
        Emit,
    ]);
    property(
        gens::vec(gens::tuple((step, gens::usize_range(0..=3))), 1..=24),
        |cx, steps| {
            let (r, l) = setup();
            let mut hosts = vec![r.host(ID)];
            let mut key = Some("start");
            let mut searches = vec![];
            let mut workers = vec![];
            let mut events = vec![("start", 0), ("start", 99)];
            for (step, age) in steps.into_iter().chain([(Run, 0), (Finish, 0)]) {
                let n = hosts.len() - 1;
                let owner = n.saturating_sub(age);
                let h = hosts[owner].clone();
                let v = r.catalog_version();
                match step {
                    Replace(sync) => {
                        cx.collect(if n > 0 { "repeated" } else { "replace" });
                        cx.collect(if sync { "immediate" } else { "empty start" });
                        let next = source(n + 1, sync, &l);
                        r.replace(next.clone()).unwrap();
                        hosts.push(next.host.get().unwrap().clone());
                        assert!(r.catalog_version() > v);
                        events.extend([("stop", n), ("start", n + 1)]);
                        key = sync.then_some("start");
                    }
                    Unknown => {
                        cx.collect("unknown");
                        let before = *l.wakes.lock().unwrap();
                        assert!(r.replace(source(88, true, &l)).is_err());
                        assert_eq!(r.catalog_version(), v);
                        assert_eq!(*l.wakes.lock().unwrap(), before)
                    }
                    Publish => {
                        cx.collect(if owner == n {
                            "live publish"
                        } else {
                            "stale publish"
                        });
                        h.publish(vec![row("direct", owner)]);
                        if owner == n {
                            key = Some("direct")
                        } else {
                            assert_eq!(r.catalog_version(), v)
                        }
                    }
                    Queue(delay) => {
                        cx.collect(if delay { "timer" } else { "worker" });
                        let target = h.clone();
                        schedule(&h, delay, move || {
                            target.publish(vec![row("worker", owner)])
                        });
                        let jobs = std::mem::take(&mut *l.jobs.lock().unwrap());
                        if owner == n {
                            assert_eq!(jobs.len(), 1)
                        }
                        for job in jobs {
                            workers.push((owner, job))
                        }
                    }
                    Run => {
                        if age % 2 == 1 {
                            workers.reverse()
                        }
                        for (source, job) in workers.drain(..) {
                            let before = r.catalog_version();
                            job();
                            if source == n {
                                key = Some("worker")
                            } else {
                                cx.collect("retired worker");
                                assert_eq!(r.catalog_version(), before)
                            }
                            check(&r, n, key)
                        }
                    }
                    Search => {
                        searches.push((n, v, r.search_job(Query::new("x"), Default::default(), 20)))
                    }
                    Finish => {
                        for (source, version, job) in searches.drain(..) {
                            let hits = job();
                            if source != n {
                                cx.collect("superseded search");
                                assert_ne!(version, v)
                            } else {
                                assert!(hits.iter().any(|hit| hit.item.plugin == ID
                                    && hit.item.key.as_str() == "suggest"
                                    && hit.data.title == format!("x{n}")))
                            }
                            assert_eq!(r.catalog_version(), v);
                        }
                    }
                    Perform => {
                        cx.collect("perform");
                        let Outcome::Done(out) = r.perform(
                            &ItemRef {
                                plugin: ID,
                                key: "suggest".into(),
                            },
                            Payload("go".into()),
                        ) else {
                            panic!("expected effect")
                        };
                        assert!(matches!(out.as_slice(),[Effect::Hud(s)] if s==&n.to_string()))
                    }
                    Emit => {
                        cx.collect("live emit");
                        hosts[n].emit(vec![Effect::Hud(n.to_string())]);
                        assert_eq!(
                            std::mem::take(&mut *l.effects.lock().unwrap()),
                            [n.to_string()]
                        );
                    }
                }
                assert_eq!(*l.events.lock().unwrap(), events);
                check(&r, hosts.len() - 1, key)
            }
            drop(r);
            let mut stops = l.events.lock().unwrap()[events.len()..].to_vec();
            stops.sort();
            assert_eq!(stops, [("stop", hosts.len() - 1), ("stop", 99)]);
        },
    )
    .check();
}

#[derive(Clone, Copy, Debug)]
enum Delivery {
    Direct,
    Worker,
    Timer,
}
#[tear_pbt::test]
fn retired_effects() {
    use Delivery::*;
    property(
        (
            gens::constant_from([Direct, Worker, Timer]),
            gens::usize_range(0..=4),
            gens::bool(),
        ),
        |cx, (mode, count, late)| {
            let (r, l) = setup();
            let old = r.host(ID);
            let deliver = || {
                let target = old.clone();
                let f = move || target.emit(vec![Effect::Hud("old".into())]);
                match mode {
                    Direct => f(),
                    Worker | Timer => schedule(&old, matches!(mode, Timer), f),
                }
            };
            let after = late || matches!(mode, Direct);
            if !after {
                deliver()
            }
            for n in 1..=count {
                r.replace(source(n, true, &l)).unwrap()
            }
            if after {
                deliver()
            }
            cx.collect(format!("{mode:?}"));
            cx.collect(if count == 0 { "live" } else { "retired" });
            for job in std::mem::take(&mut *l.jobs.lock().unwrap()) {
                job()
            }
            assert_eq!(l.effects.lock().unwrap().len(), usize::from(count == 0));
        },
    )
    .check();
}

#[tear_pbt::test]
fn queued_search_after_retirement() {
    property(gens::usize_range(0..=4), |cx, count| {
        let (r, l) = setup();
        let job = r.search_job(Query::new("x"), Default::default(), 20);
        for n in 1..=count {
            r.replace(source(n, true, &l)).unwrap();
        }
        cx.collect(if count == 0 { "live" } else { "retired" });
        let hits = job();
        for hit in hits
            .iter()
            .filter(|h| h.item.plugin == ID && !h.item.key.as_str().starts_with("command/"))
        {
            assert_eq!(
                hit.data.title,
                format!("x{count}"),
                "retired {}",
                hit.item.key.as_str()
            );
        }
        if count == 0 {
            assert_eq!(hits.len(), 6)
        }
    })
    .check();
}
