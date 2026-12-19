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
    suggestions: Mutex<Vec<usize>>,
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
        self.log.suggestions.lock().unwrap().push(self.n);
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
                            l.suggestions.lock().unwrap().clear();
                            let hits = job();
                            assert_eq!(
                                *l.suggestions.lock().unwrap(),
                                if source == n { vec![n, 99] } else { vec![99] },
                                "queued generation calls"
                            );
                            if source != n {
                                cx.collect("superseded search");
                                assert_ne!(version, v);
                                assert!(
                                    hits.iter().all(|hit| hit.item.plugin != ID),
                                    "retired contribution"
                                );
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
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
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
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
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
        assert_eq!(
            *l.suggestions.lock().unwrap(),
            if count == 0 { vec![0, 99] } else { vec![99] },
            "suggest calls"
        );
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
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn queued_search_after_shutdown_skips_every_provider() {
    let (r, log) = setup();
    let job = r.search_job(Query::new("x"), Default::default(), 20);
    drop(r);
    assert!(job().is_empty());
    assert!(log.suggestions.lock().unwrap().is_empty());
}

#[test]
fn retired_top_hit_does_not_consume_the_limit() {
    // The first provider returns before replacement. The second retires it
    // during collection, before ranking starts, without relying on timing.
    struct Peer {
        registry: OnceLock<std::sync::Weak<Registry>>,
        log: Arc<Log>,
    }
    impl Plugin for Peer {
        fn manifest(&self) -> Manifest {
            Manifest::new("peer", "Peer")
        }

        fn suggest(&self, _: &Query) -> Vec<Item> {
            let r = self.registry.get().unwrap().upgrade().unwrap();
            r.replace(source(1, true, &self.log)).unwrap();
            vec![row("survivor", 99)]
        }
    }

    let log = Arc::new(Log::default());
    let peer = Arc::new(Peer {
        registry: OnceLock::new(),
        log: log.clone(),
    });
    let registry =
        Arc::new(Registry::new(vec![source(0, true, &log), peer.clone()], log.clone()).unwrap());
    peer.registry.set(Arc::downgrade(&registry)).unwrap();
    registry.start();
    let usage = ["suggest", "start", "command/a"]
        .into_iter()
        .map(|key| {
            (
                ItemRef {
                    plugin: ID,
                    key: key.into(),
                },
                100.0,
            )
        })
        .collect();
    let hits = registry.search_job(Query::new("x"), usage, 1)();
    assert_eq!(*log.suggestions.lock().unwrap(), [0]);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].item.plugin, PluginId("peer"));
    assert_eq!(hits[0].item.key.as_str(), "survivor");
}

// A bounded handshake makes a lock accidentally held across a callback fail
// the test instead of hanging the suite.
struct Gate {
    reached: std::sync::mpsc::Sender<()>,
    resume: Mutex<std::sync::mpsc::Receiver<()>>,
}
struct Control {
    reached: std::sync::mpsc::Receiver<()>,
    resume: std::sync::mpsc::Sender<()>,
}
fn gate() -> (Gate, Control) {
    let (tx, reached) = std::sync::mpsc::channel();
    let (resume, rx) = std::sync::mpsc::channel();
    (
        Gate {
            reached: tx,
            resume: Mutex::new(rx),
        },
        Control { reached, resume },
    )
}
impl Gate {
    fn pause(&self) {
        self.reached.send(()).unwrap();
        self.resume
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
    }
}
impl Control {
    fn wait(&self) {
        self.reached.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    fn release(&self) {
        self.resume.send(()).unwrap();
    }
}

#[derive(Default)]
struct Gated {
    start: Option<Gate>,
    stop: Option<Gate>,
    host: OnceLock<Host>,
    events: Mutex<Vec<String>>,
    actions: Arc<Mutex<Vec<&'static str>>>,
}
struct Page(Arc<Mutex<Vec<&'static str>>>);
impl View for Page {
    fn title(&self) -> &str {
        "live"
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List { sections: &[] }
    }
    fn perform(&mut self, _: Payload, _: &Host) -> Outcome {
        self.0.lock().unwrap().push("view");
        Outcome::Done(Vec::new())
    }
}

impl Plugin for Gated {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Gated")
            .subscribe(Topic::PanelShown)
            .subscribe(Topic::Clipboard)
    }
    fn start(&self, host: Host) {
        assert!(self.host.set(host).is_ok());
        if let Some(gate) = &self.start {
            gate.pause();
        }
        self.events.lock().unwrap().push("started".into());
    }
    fn stop(&self) {
        if let Some(gate) = &self.stop {
            let host = self.host.get().unwrap();
            host.publish(vec![row("stop", 0)]);
            host.emit(vec![Effect::Hud("stale".into())]);
            gate.pause();
        }
    }
    fn on_event(&self, event: &Event, _: &Host) {
        let label = match event {
            Event::PanelShown => "panel".into(),
            Event::ClipboardChanged(clip) => clip.text.clone().unwrap(),
        };
        self.events.lock().unwrap().push(label);
    }
    fn perform(&self, _: Payload, _: &Host) -> Outcome {
        self.actions.lock().unwrap().push("perform");
        Outcome::Done(vec![])
    }
    fn open(&self, _: &CommandId, _: Host) -> Option<Box<dyn View>> {
        self.actions.lock().unwrap().push("open");
        Some(Box::new(Page(self.actions.clone())))
    }
}

fn assert_retry(outcome: Outcome) {
    assert!(matches!(outcome, Outcome::Done(effects)
        if matches!(effects.as_slice(), [Effect::Hud(text)] if text=="Applying settings — try again")));
}

#[tear_pbt::test]
fn routing_during_replacement() {
    property(gens::vec(gens::bool(), 1..=6), |cx, events| {
        let (stop, stopping) = gate();
        let (start, starting) = gate();
        let old = Arc::new(Gated {
            stop: Some(stop),
            ..Default::default()
        });
        let next = Arc::new(Gated {
            start: Some(start),
            ..Default::default()
        });
        let log = Arc::new(Log::default());
        let registry =
            Registry::new(vec![old.clone(), source(99, true, &log)], log.clone()).unwrap();
        let cmd = CommandRef {
            plugin: ID,
            command: CommandId("go"),
        };
        let item = ItemRef {
            plugin: ID,
            key: "action".into(),
        };
        let payload = || Payload("toggle".into());
        assert_retry(registry.perform(&item, payload()));
        assert_retry(registry.open(&cmd).outcome);
        registry.start();
        let host = registry.host(ID);
        let mut view = registry.open(&cmd).outcome.unwrap();
        let version = registry.catalog_version();
        let mut expected = vec!["started".to_owned()];
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| registry.replace(next.clone()).unwrap());
            for (phase, control) in [("stop", &stopping), ("start", &starting)] {
                control.wait();
                assert!(!host.is_active());
                assert_eq!(registry.replacement_generation(ID), Some(0));
                assert_retry(registry.perform(&item, payload()));
                assert_retry(registry.open(&cmd).outcome);
                assert_retry(view.perform(payload(), &host));
                assert_eq!(view.title(), "");
                host.spawn(|| panic!("retired job scheduled"));
                assert!(log.jobs.lock().unwrap().is_empty());
                if phase == "stop" {
                    assert_eq!(registry.catalog_version(), version);
                }
                assert!(log.effects.lock().unwrap().is_empty());
                let peer = ItemRef {
                    plugin: PluginId("peer"),
                    key: "action".into(),
                };
                let Outcome::Done(effects) = registry.perform(&peer, payload()) else {
                    panic!("peer should stay available")
                };
                assert!(matches!(&effects[..], [Effect::Hud(s)] if s == "99"));
                for (index, clipboard) in events.iter().enumerate() {
                    if *clipboard {
                        cx.collect("clipboard");
                        let label = format!("{phase}-{index}");
                        registry.dispatch(&Event::ClipboardChanged(Clip::text(&label)));
                        expected.push(label);
                    } else {
                        cx.collect("panel");
                        registry.dispatch(&Event::PanelShown);
                        expected.push("panel".into());
                    }
                }
                assert!(next.events.lock().unwrap().is_empty());
                assert!(next.actions.lock().unwrap().is_empty());
                control.release();
            }
            worker.join().unwrap();
        });
        assert_eq!(registry.replacement_generation(ID), Some(1));
        assert_eq!(registry.replacement_generation(PluginId("peer")), Some(0));
        assert_eq!(*old.events.lock().unwrap(), ["started"]);
        assert_eq!(*next.events.lock().unwrap(), expected);
        assert_retry(view.perform(payload(), &registry.host(ID)));
        assert_eq!(*old.actions.lock().unwrap(), ["open"]);
        registry.perform(&item, payload());
        let fresh = registry.open(&cmd);
        assert_eq!(fresh.generation, Some(1));
        assert_eq!(fresh.outcome.unwrap().title(), "live");
        assert_eq!(*next.actions.lock().unwrap(), ["perform", "open"]);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
