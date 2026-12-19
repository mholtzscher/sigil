use sigil_core::*;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use tear_pbt::prelude::*;

type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Queue(Mutex<Vec<Job>>);
impl Services for Queue {
    fn spawn(&self, f: Job) {
        self.0.lock().unwrap().push(f);
    }
    fn wake(&self) {
        panic!("unexpected wake")
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

#[test]
fn default_delay_runs_on_the_queued_worker() {
    let queue = Arc::new(Queue::default());
    let host = Registry::new(vec![], queue.clone())
        .unwrap()
        .host(PluginId("p"));
    let delay = Duration::from_millis(10);
    let (tx, rx) = mpsc::channel();
    host.spawn_after(delay, move || {
        tx.send((thread::current().id(), Instant::now())).unwrap()
    });
    assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    let job = {
        let mut jobs = queue.0.lock().unwrap();
        assert_eq!(jobs.len(), 1);
        jobs.pop().unwrap()
    };
    let worker = thread::spawn(move || {
        let start = Instant::now();
        job();
        start
    });
    let worker_id = worker.thread().id();
    let start = worker.join().unwrap();
    let (id, fired) = rx.try_recv().unwrap();
    assert_eq!(id, worker_id);
    assert!(fired.duration_since(start) >= delay);
}

#[derive(Default)]
struct Log {
    wakes: Mutex<usize>,
    effects: Mutex<Vec<(PluginId, Vec<Effect>)>>,
    calls: Mutex<Vec<(PluginId, String)>>,
}
impl Services for Log {
    fn spawn(&self, _: Job) {
        unreachable!()
    }
    fn wake(&self) {
        *self.wakes.lock().unwrap() += 1;
    }
    fn emit(&self, id: PluginId, effects: Vec<Effect>) {
        self.effects.lock().unwrap().push((id, effects));
    }
    fn read_clipboard_text(&self, reply: Box<dyn FnOnce(Option<String>) + Send>) {
        reply(Some("clip".into()));
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
struct Source(PluginId, Arc<Log>);
struct Page(PluginId);
impl View for Page {
    fn title(&self) -> &str {
        self.0.0
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List { sections: &[] }
    }
}
fn item(key: &str, title: &str) -> Item {
    Item::new(key, title, Action::new("go", Effect::Close))
}
impl Plugin for Source {
    fn manifest(&self) -> Manifest {
        let m = Manifest::new(self.0.0, "source").subscribe(if self.0 == A {
            Topic::PanelShown
        } else {
            Topic::Clipboard
        });
        if self.0 == A {
            m.command(Command::view("go", "x command").icon(Icon::Symbol("star")))
        } else {
            m
        }
    }
    fn start(&self, h: Host) {
        assert_eq!(h.plugin(), self.0);
        self.1.calls.lock().unwrap().push((self.0, "start".into()));
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        self.1
            .calls
            .lock()
            .unwrap()
            .push((self.0, q.as_str().into()));
        vec![
            item("command/go", "fake"),
            item("command/", "fake"),
            item("Command/go", "live"),
            item("dup", "live"),
        ]
    }
    fn perform(&self, p: Payload, h: &Host) -> Outcome {
        assert_eq!(h.plugin(), self.0);
        h.emit(vec![Effect::Hud(p.0.to_string()), Effect::Close]);
        Outcome::Done(vec![Effect::Hud(self.0.0.into())])
    }
    fn open(&self, c: &CommandId, h: Host) -> Option<Box<dyn View>> {
        assert_eq!(h.plugin(), self.0);
        (*c == CommandId("go")).then(|| Box::new(Page(self.0)) as Box<dyn View>)
    }
    fn on_event(&self, e: &Event, h: &Host) {
        assert_eq!(h.plugin(), self.0);
        self.1.calls.lock().unwrap().push((
            self.0,
            match e {
                Event::PanelShown => "panel",
                Event::ClipboardChanged(_) => "clip",
            }
            .into(),
        ));
    }
}
const A: PluginId = PluginId("a");
const B: PluginId = PluginId("b");
fn registry(ids: &[PluginId], log: &Arc<Log>) -> Result<Registry, RegistryError> {
    Registry::new(
        ids.iter()
            .map(|&id| Arc::new(Source(id, log.clone())) as Arc<dyn Plugin>)
            .collect(),
        log.clone(),
    )
}

#[tear_pbt::test]
fn routes_by_owner() {
    property(
        (
            gens::constant_from([A, B, PluginId("missing")]),
            gens::string_of(gens::char(), 0..=16),
            gens::bool(),
        ),
        |cx, (plugin, text, reverse)| {
            cx.collect(plugin.0);
            let log = Arc::new(Log::default());
            let ids = if reverse { [B, A] } else { [A, B] };
            let err = registry(&[ids[0], ids[1], ids[0]], &log).err().unwrap();
            assert_eq!(err.to_string(), format!("duplicate plugin id: {}", ids[0]));
            let r = registry(&ids, &log).unwrap();
            assert_eq!(r.manifests().iter().map(|m| m.id).collect::<Vec<_>>(), ids);
            r.start();
            r.dispatch(&Event::PanelShown);
            r.dispatch(&Event::ClipboardChanged(Clip::text(&text)));
            assert_eq!(
                *log.calls.lock().unwrap(),
                [
                    (ids[0], "start".into()),
                    (ids[1], "start".into()),
                    (A, "panel".into()),
                    (B, "clip".into())
                ]
            );
            let (tx, rx) = mpsc::channel();
            r.host(plugin)
                .read_clipboard_text(move |s| tx.send(s).unwrap());
            assert_eq!(rx.try_recv(), Ok(Some("clip".into())));
            let cmd = CommandRef {
                plugin,
                command: CommandId("go"),
            };
            assert!(matches!(r.open(&CommandRef {
                command: CommandId("?"),
                ..cmd
            }).outcome, Outcome::Done(effects) if effects.is_empty()));
            let opened = r.open(&cmd);
            assert_eq!(opened.generation, ids.contains(&plugin).then_some(0));
            let page = opened.outcome;
            let Outcome::Done(out) = r.perform(
                &ItemRef {
                    plugin,
                    key: "x".into(),
                },
                Payload(text.clone().into()),
            ) else {
                panic!("expected effects")
            };
            let effects = log.effects.lock().unwrap();
            if ids.contains(&plugin) {
                assert_eq!(page.unwrap().title(), plugin.0);
                assert!(matches!(out.as_slice(),[Effect::Hud(name)] if name==plugin.0));
                assert_eq!(effects.len(), 1);
                assert_eq!(effects[0].0, plugin);
                assert!(
                    matches!(effects[0].1.as_slice(),[Effect::Hud(s),Effect::Close] if s==&text)
                );
            } else {
                assert!(
                    matches!(page, Outcome::Done(effects) if effects.is_empty())
                        && out.is_empty()
                        && effects.is_empty(),
                    "unknown owner"
                );
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn deferred_catalog_jobs() {
    let publish = gens::tuple((
        gens::constant_from([A, B]),
        gens::constant_from([
            "",
            "command",
            "xcommand/",
            "command/other",
            "command/go",
            "dup",
            "clear",
        ]),
    ));
    property(
        (gens::vec(publish, 1..=9), gens::usize_range(0..=8)),
        |cx, (steps, limit)| {
            let log = Arc::new(Log::default());
            let r = registry(&[A, B], &log).unwrap();
            assert_eq!(r.catalog_version(), 0);
            r.start();
            let mut jobs = vec![];
            let mut slots = [None, None];
            for (i, (id, key)) in steps.into_iter().enumerate() {
                jobs.push((
                    r.search_job(Query::new(" x "), Default::default(), 20),
                    slots.clone(),
                ));
                let title = format!("x {i}");
                let items = if key == "clear" {
                    vec![]
                } else {
                    vec![item(key, &title)]
                };
                slots[usize::from(id == B)] = match key {
                    "clear" => {
                        cx.collect("clear");
                        None
                    }
                    "command/other" | "command/go" => {
                        cx.collect("reserved");
                        None
                    }
                    "dup" => {
                        cx.collect("override");
                        None
                    }
                    _ => Some((key, title)),
                };
                r.host(id).publish(items);
                assert_eq!(r.catalog_version(), i as u64 + 2, "version");
                assert_eq!(*log.wakes.lock().unwrap(), i + 2, "wake");
            }
            jobs.push((r.search_job(Query::new("x"), Default::default(), 20), slots));
            let limited = r.search_job(Query::new("x"), Default::default(), limit);
            assert_eq!(log.calls.lock().unwrap().len(), 2, "lazy suggestions");
            // A new publication from each worker must leave both slots visible
            // without changing any of the queued searches.
            let before = r.catalog_version();
            thread::scope(|scope| {
                for id in [A, B] {
                    let host = r.host(id);
                    scope.spawn(move || host.publish(vec![item("new", "x new")]));
                }
            });
            assert_eq!(r.catalog_version(), before + 2);
            assert_eq!(*log.wakes.lock().unwrap() as u64, before + 2);
            let recent = r.search_job(
                Query::new(""),
                [A, B]
                    .into_iter()
                    .map(|plugin| {
                        (
                            ItemRef {
                                plugin,
                                key: "new".into(),
                            },
                            if plugin == A { 1.0 } else { 2.0 },
                        )
                    })
                    .collect(),
                2,
            );
            let mut prefix = None;
            for (job, expected) in jobs.into_iter().rev() {
                let hits = job();
                if prefix.is_none() {
                    prefix = Some(
                        hits.iter()
                            .take(limit)
                            .map(|h| h.item.clone())
                            .collect::<Vec<_>>(),
                    );
                }
                assert_eq!(
                    hits.len(),
                    5 + expected.iter().flatten().count(),
                    "snapshot size"
                );
                for (plugin, slot) in [A, B].into_iter().zip(expected) {
                    let find = |key: &str| {
                        hits.iter()
                            .find(|h| h.item.plugin == plugin && h.item.key.as_str() == key)
                            .unwrap()
                    };
                    for key in ["Command/go", "dup"] {
                        assert_eq!(find(key).data.title, "live", "suggestion");
                    }
                    if let Some((key, title)) = slot {
                        assert_eq!(find(key).data.title, title, "captured publication");
                    }
                    if plugin == A {
                        let command = &find("command/go").data;
                        assert_eq!(command.title, "x command");
                        assert!(matches!(command.icon, Icon::Symbol("star")));
                        assert!(matches!(
                            command.actions.primary().run,
                            Run::Effect(Effect::OpenCommand(CommandRef {
                                plugin: A,
                                command: CommandId("go")
                            }))
                        ));
                    }
                }
            }
            assert_eq!(
                limited().into_iter().map(|h| h.item).collect::<Vec<_>>(),
                prefix.unwrap(),
                "limit"
            );
            let hits = thread::spawn(recent).join().unwrap();
            assert_eq!(
                hits.iter().map(|h| h.item.plugin).collect::<Vec<_>>(),
                [B, A]
            );
            let calls = log.calls.lock().unwrap();
            assert_eq!(calls.len(), 2 + 2 * *log.wakes.lock().unwrap());
            assert!(
                calls[2..calls.len() - 2]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|pair| pair == &[(A, "x".into()), (B, "x".into())])
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
