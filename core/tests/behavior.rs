use sigil_core::*;
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
const A: PluginId = PluginId("a");
const B: PluginId = PluginId("b");
fn id(key: &str) -> ItemRef {
    ItemRef {
        plugin: A,
        key: key.into(),
    }
}
fn item(key: &str, title: &str) -> Item {
    Item::new(key, title, Action::new("Open", Effect::Hud(title.into())))
}
#[test]
fn sensitivity_is_opt_in() {
    let entry = item("clip", "Private text");
    assert_eq!(entry.sensitive, None);
    assert_eq!(entry.sensitive("Text").sensitive.as_deref(), Some("Text"));
}
#[test]
fn keyword_requires_argument() {
    assert!(Query::new("  ").is_empty());
    assert_eq!(Query::new("web ").split_keyword(), None);
    assert_eq!(
        Query::new(" web  \t two words ").split_keyword(),
        Some(("web", "two words"))
    );
}
#[test]
fn primary_precedes_extra_actions() {
    let i = item("x", "Foo");
    assert_eq!(i.actions.len(), 1);
    let i = i.action(Action::new("Copy", Effect::Copy(Clip::text("foo"))));
    assert_eq!(i.actions.primary().title, "Open");
    assert_eq!(
        i.actions
            .iter()
            .map(|a| a.title.as_ref())
            .collect::<Vec<_>>(),
        ["Open", "Copy"]
    );
}
#[test]
fn fuzzy_keywords_suggestions_and_stable_ties() {
    for _ in 0..10 {
        let c = Catalogs::default();
        c.publish(B, vec![item("b", "Firefox")]);
        c.publish(
            A,
            vec![
                item("z", "Firefox"),
                item("a", "Firefox"),
                item("kw", "Browser").keyword("Firefox"),
                item("miss", "Mail"),
            ],
        );
        let hits = search(
            &c.snapshot(),
            vec![(A, vec![item("free", "Answer"), item("suggest", "Firefox")])],
            &Query::new("ffx"),
            &Default::default(),
            10,
        );
        // Suggested stratum dominates catalog matches regardless of score;
        // within Normal, exact title ties break by plugin then key, and the
        // halved keyword score ranks below a real title match.
        assert_eq!(
            hits.iter().map(|h| h.item.key.as_str()).collect::<Vec<_>>(),
            ["suggest", "free", "a", "z", "b", "kw"]
        );
        assert_eq!(hits[0].stratum, Stratum::Suggested);
        assert_eq!(hits[1].stratum, Stratum::Suggested);
        assert!(hits[2..].iter().all(|h| h.stratum == Stratum::Normal));
        assert!(hits[2].score > hits[5].score);
    }
}
#[test]
fn empty_query_shows_all_used_first_then_unused_alphabetically() {
    let c = Catalogs::default();
    c.publish(
        A,
        vec![
            item("x", "Z"),
            item("y", "Beta"),
            item("z", "Alpha"),
            item("never", "Unused"),
        ],
    );
    let f = FrecencySnapshot::from([(id("x"), 1.001), (id("y"), 1.), (id("z"), 1.)]);
    let run = |limit| {
        let hits = search(&c.snapshot(), vec![], &Query::new(""), &f, limit);
        assert!(
            hits.iter().all(|h| h.stratum == Stratum::Normal),
            "empty query stratum"
        );
        hits.into_iter().map(|h| h.item).collect::<Vec<_>>()
    };
    // Used items first by descending usage (x, then Alpha/Beta tie at 1.0),
    // then every unused catalog item alphabetically by title, up to limit.
    assert_eq!(run(10), [id("x"), id("z"), id("y"), id("never")]);
    assert_eq!(run(2), [id("x"), id("z")]);
    assert_eq!(run(0), Vec::<ItemRef>::new());
}
#[test]
fn publication_is_scoped_and_snapshots_are_stable() {
    let c = Catalogs::default();
    c.publish(A, vec![item("a", "Test")]);
    c.publish(B, vec![item("b", "Test")]);
    let old = c.snapshot();
    let version = c.version();
    c.publish(A, vec![]);
    assert!(c.version() > version);
    let run = |s: &CatalogSnapshot| search(s, vec![], &Query::new("Test"), &Default::default(), 5);
    assert_eq!(run(&old).len(), 2);
    let hits = run(&c.snapshot());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].item.plugin, B);
}
#[derive(Default)]
struct Queue {
    emitted: Mutex<Vec<(PluginId, Vec<Effect>)>>,
    jobs: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    wakes: AtomicUsize,
}
impl Queue {
    fn run_last(&self) {
        let job = self.jobs.lock().unwrap().pop().unwrap();
        job()
    }
}
impl Services for Queue {
    fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {
        self.emitted.lock().unwrap().push((plugin, effects));
    }
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        self.jobs.lock().unwrap().push(job)
    }
    fn wake(&self) {
        self.wakes.fetch_add(1, Ordering::Relaxed);
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
#[test]
fn default_spawn_after_runs_the_job_inline_with_inline_services() {
    struct Inline;
    impl Services for Inline {
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
            job();
        }
        fn wake(&self) {}
        fn data_dir(&self) -> PathBuf {
            unreachable!()
        }
        fn cache_dir(&self) -> PathBuf {
            unreachable!()
        }
    }
    let registry = Registry::new(vec![Arc::new(Demo)], Arc::new(Inline)).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    registry
        .host(A)
        .spawn_after(std::time::Duration::ZERO, move || tx.send(()).unwrap());
    assert_eq!(rx.try_recv(), Ok(()));
}

#[test]
fn default_clipboard_read_replies_with_none() {
    let registry = Registry::new(vec![Arc::new(Demo)], Arc::new(Queue::default())).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    registry
        .host(A)
        .read_clipboard_text(move |text| tx.send(text).unwrap());
    assert_eq!(rx.try_recv().unwrap(), None);
}

#[test]
fn worker_effects_keep_plugin_and_order() {
    let services = Arc::new(Queue::default());
    let registry = Registry::new(vec![Arc::new(Demo)], services.clone()).unwrap();
    let host = registry.host(A);
    std::thread::spawn(move || host.emit(vec![Effect::Hud("Done".into()), Effect::Close]))
        .join()
        .unwrap();
    let emitted = services.emitted.lock().unwrap();
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].0, A);
    assert!(
        matches!(emitted[0].1.as_slice(), [Effect::Hud(message), Effect::Close] if message == "Done")
    );
}

#[test]
fn form_fields_preserve_values_and_validation() {
    let options = vec![("ro".to_owned(), "Read only".to_owned())];
    let form = Form {
        fields: vec![
            Field::text("name", "Name")
                .placeholder("Account")
                .value("a")
                .error("Too short"),
            Field::password("token", "Token"),
            Field::dropdown("access", "Access", options.clone()).value("ro"),
        ],
        submit_title: "Save".into(),
    };
    let [name, token, access] = form.fields.as_slice() else {
        panic!("expected three fields")
    };
    assert!(matches!(name.kind, FieldKind::Text));
    assert_eq!(
        (name.id, name.label.as_str(), name.value.as_str()),
        ("name", "Name", "a")
    );
    assert_eq!(name.placeholder, "Account");
    assert_eq!(name.error.as_deref(), Some("Too short"));
    assert!(matches!(token.kind, FieldKind::Password));
    assert!(token.value.is_empty() && token.error.is_none());
    assert!(matches!(&access.kind, FieldKind::Dropdown(pairs) if pairs == &options));
    assert_eq!(access.value, "ro");
}

#[tear_pbt::test]
fn inline_argument_contract() {
    use tear_pbt::prelude::*;

    struct Inline {
        payload: Payload,
        values: Vec<String>,
    }
    impl Plugin for Inline {
        fn manifest(&self) -> Manifest {
            Manifest::new("b", "Inline")
        }
        fn perform_with_args(&self, p: Payload, args: Vec<String>, host: &Host) -> Outcome {
            assert_eq!(host.plugin(), B);
            assert_eq!(p, self.payload);
            assert_eq!(args, self.values);
            Outcome::Done(vec![Effect::Close])
        }
    }

    let text = || gens::constant_from(["", "x", "two words", " é "]).map(String::from);
    let kind = gens::constant_from([
        FieldKind::Text,
        FieldKind::Password,
        FieldKind::Dropdown(vec![
            ("b".into(), "Beta".into()),
            ("a".into(), "Alpha".into()),
        ]),
    ]);
    let descriptor =
        gens::tuple((text(), gens::bool(), kind)).map(|(placeholder, optional, kind)| Argument {
            placeholder,
            optional,
            kind,
        });
    property(
        (gens::vec(descriptor, 0..=3), gens::vec(text(), 0..=3), text()),
        |_, (descriptors, values, raw)| {
            let entry = item("x", "Run");
            assert!(entry.arguments.is_empty());
            assert_eq!(entry.arguments(descriptors.clone()).arguments, descriptors);

            let payload = Payload(raw.into());
            let inline = Inline { payload: payload.clone(), values: values.clone() };
            let registry = Registry::new(vec![Arc::new(Demo), Arc::new(inline)], Arc::new(Queue::default())).unwrap();
            registry.start();
            let target = ItemRef { plugin: B, key: "x".into() };
            let result = registry.perform_with_args(&target, payload.clone(), values.clone());
            assert!(matches!(result, Outcome::Done(e) if matches!(e.as_slice(), [Effect::Close])));

            let fallback = registry.perform_with_args(&id("x"), payload.clone(), values);
            assert!(matches!(fallback, Outcome::Done(e) if matches!(e.as_slice(), [Effect::Hud(s)] if s == payload.0.as_ref())));
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn inline_dispatch_retries_during_replacement() {
    struct Replacement(std::sync::Weak<Registry>);
    impl Plugin for Replacement {
        fn manifest(&self) -> Manifest {
            Demo.manifest()
        }
        fn start(&self, _: Host) {
            let registry = self.0.upgrade().unwrap();
            let result = registry.perform_with_args(&id("x"), Payload("go".into()), vec![]);
            assert!(matches!(result, Outcome::Done(e) if matches!(e.as_slice(),
                [Effect::Hud(s)] if s == "Applying settings — try again")));
        }
    }
    let registry =
        Arc::new(Registry::new(vec![Arc::new(Demo)], Arc::new(Queue::default())).unwrap());
    registry.start();
    registry
        .replace(Arc::new(Replacement(Arc::downgrade(&registry))))
        .unwrap();
}

struct Demo;
impl Plugin for Demo {
    fn manifest(&self) -> Manifest {
        Manifest::new("a", "Demo").command(Command::view("go", "Navigate"))
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        assert_eq!(host.plugin(), A);
        Outcome::Done(vec![Effect::Hud(p.0.to_string())])
    }
}
#[test]
fn registry_checks_ids_and_keeps_commands() {
    let s = Arc::new(Queue::default());
    assert!(Registry::new(vec![Arc::new(Demo), Arc::new(Demo)], s.clone()).is_err());
    let r = Registry::new(vec![Arc::new(Demo)], s).unwrap();
    r.start();
    let version = r.catalog_version();
    let host = r.host(A);
    host.publish(vec![item("x", "Other")]);
    host.publish(vec![]);
    assert!(r.catalog_version() > version);
    let hits = r.search_job(Query::new("nav"), Default::default(), 5)();
    assert_eq!(hits.len(), 1);
    assert!(matches!(
        hits[0].data.actions.primary().run,
        Run::Effect(Effect::OpenCommand(CommandRef {
            plugin: A,
            command: CommandId("go")
        }))
    ));
}
#[test]
fn latest_discards_stale_cancelled_and_dropped_jobs() {
    let s = Arc::new(Queue::default());
    let r = Registry::new(vec![], s.clone()).unwrap();
    let latest = r.host(A).latest();
    latest.request(|| 1);
    latest.request(|| 2);
    s.run_last();
    s.run_last();
    assert_eq!(latest.take(), Some(2));
    assert_eq!(latest.take(), None);
    latest.request(|| 3);
    latest.cancel();
    s.run_last();
    assert_eq!(latest.take(), None);
    latest.request(|| 4);
    drop(latest);
    s.run_last();
    assert_eq!(s.wakes.load(Ordering::Relaxed), 1);
}
struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sigil-core-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn atomic_write_skips_stale_temp() {
    let dir = TestDir::new();
    let stale = dir.0.join(format!(".sigil-{}-0.tmp", std::process::id()));
    fs::write(&stale, b"stale").unwrap();
    let path = dir.0.join("settings");
    fs::write(&path, b"old").unwrap();
    write_atomic(&path, b"new").unwrap();
    assert_eq!(fs::read(path).unwrap(), b"new");
    assert_eq!(fs::read(stale).unwrap(), b"stale");
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn failed_rename_preserves_destination_and_removes_temp() {
    let dir = TestDir::new();
    let destination = dir.0.join("existing");
    fs::create_dir(&destination).unwrap();
    let original = destination.join("original");
    fs::write(&original, b"original").unwrap();
    assert!(write_atomic(&destination, b"replacement").is_err());
    assert_eq!(fs::read(original).unwrap(), b"original");
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn history_recovers_round_trips_and_decays() {
    let temp = TestDir::new();
    let dir = &temp.0;
    let path = dir.join("usage.json");
    assert!(Frecency::load(&path).snapshot(0).is_empty());
    fs::write(&path, b"{broken").unwrap();
    let mut history = Frecency::load(&path);
    assert!(history.snapshot(0).is_empty());
    let old = id("/one/two");
    let new = id("new");
    assert_eq!(serde_json::to_string(&old).unwrap(), r#""a//one/two""#);
    history.record(&old, None, 0);
    history.record(&old, None, 0);
    history.record(&old, None, 0);
    history.record(&old, None, 0);
    let stale = history.pending_save().unwrap();
    let now = 10 * 86400;
    history.record(&new, None, now);
    let newest = history.pending_save().unwrap();
    std::thread::spawn(move || newest.write())
        .join()
        .unwrap()
        .unwrap();
    stale.write().unwrap();
    let scores = Frecency::load(&path).snapshot(now);
    // 4 launches decayed over one 10-day half-life: 4 * 0.5 = 2.
    assert_eq!(scores.usage(&old), 2.);
    assert_eq!(scores.usage(&new), 1.);
    assert!(scores.query_affinities(&Query::new("cal")).is_empty());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn reserved_keys_cannot_impersonate_commands() {
    struct Imposter;
    impl Plugin for Imposter {
        fn manifest(&self) -> Manifest {
            Demo.manifest()
        }
        fn suggest(&self, _: &Query) -> Vec<Item> {
            vec![
                item("command/go", "Navigate fake"),
                item("command/extra", "Navigate extra"),
                item("ok", "Navigate suggestion"),
            ]
        }
    }
    let r = Registry::new(vec![Arc::new(Imposter)], Arc::new(Queue::default())).unwrap();
    r.start();
    r.host(A).publish(vec![
        item("command/bad", "Navigate bad"),
        item("commands", "Navigate catalog"),
    ]);
    let hits = r.search_job(Query::new("nav"), Default::default(), 10)();
    assert_eq!(hits.len(), 3);
    for title in ["Navigate", "Navigate suggestion", "Navigate catalog"] {
        assert!(hits.iter().any(|h| h.data.title == title));
    }
}
#[test]
fn suggestions_override_higher_scoring_catalog_duplicates_before_limit() {
    let c = Catalogs::default();
    c.publish(
        A,
        vec![
            item("same", "Find"),
            item("other", "Find"),
            item("other", "Find"),
        ],
    );
    c.publish(B, vec![item("same", "Find")]);
    let hits = search(
        &c.snapshot(),
        vec![(A, vec![item("same", "Answer"), item("same", "Answer")])],
        &Query::new("find"),
        &Default::default(),
        3,
    );
    assert_eq!(hits.len(), 3);
    assert_eq!(hits.iter().filter(|h| h.item == id("same")).count(), 1);
    assert_eq!(
        hits.iter()
            .find(|h| h.item == id("same"))
            .unwrap()
            .data
            .title,
        "Answer"
    );
    assert!(hits.iter().any(|h| h.item.plugin == B));
}

struct Reloadable {
    id: PluginId,
    name: &'static str,
    stops: Arc<AtomicUsize>,
}
impl Plugin for Reloadable {
    fn manifest(&self) -> Manifest {
        Manifest::new(self.id.0, self.name).command(Command::view(self.name, self.name))
    }
    fn start(&self, host: Host) {
        host.publish(vec![item("live", self.name)]);
        host.clone()
            .spawn(move || host.publish(vec![item("late", "Late job")]));
    }
    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn empty_query_lists_commands_after_used_items() {
    let plugin = |id, name| {
        Arc::new(Reloadable {
            id,
            name,
            stops: Default::default(),
        })
    };
    let registry = Registry::new(
        vec![plugin(A, "Zulu"), plugin(B, "Alpha")],
        Arc::new(Queue::default()),
    )
    .unwrap();
    registry.start();
    let run = |history, limit| {
        let hits = registry.search_job(Query::new(""), history, limit)();
        assert!(
            hits.iter().all(|hit| hit.stratum == Stratum::Normal),
            "empty query stratum"
        );
        hits.into_iter()
            .map(|hit| {
                format!(
                    "{}:{}:{}",
                    hit.item.plugin,
                    hit.item.key.as_str(),
                    hit.data.title
                )
            })
            .collect::<Vec<_>>()
    };
    // Show-all: with no history every item (live catalog entries and commands)
    // appears alphabetically by title, then plugin id, then key.
    assert_eq!(
        run(Default::default(), 10),
        [
            "b:command/Alpha:Alpha",
            "b:live:Alpha",
            "a:command/Zulu:Zulu",
            "a:live:Zulu",
        ]
    );
    // Used items rise first by descending usage; the remaining unused items
    // (commands included) follow alphabetically.
    let history = FrecencySnapshot::from([(id("live"), 2.), (id("command/Zulu"), 1.)]);
    assert_eq!(
        run(history.clone(), 10),
        [
            "a:live:Zulu",
            "a:command/Zulu:Zulu",
            "b:command/Alpha:Alpha",
            "b:live:Alpha",
        ]
    );
    assert_eq!(run(history, 2), ["a:live:Zulu", "a:command/Zulu:Zulu"]);
}

#[test]
fn replacing_a_plugin_retires_its_hosts_and_replaces_commands() {
    let queue = Arc::new(Queue::default());
    let stops = Arc::new(AtomicUsize::new(0));
    let plugin = |id, name| {
        Arc::new(Reloadable {
            id,
            name,
            stops: stops.clone(),
        })
    };
    let registry = Registry::new(vec![plugin(A, "Old")], queue.clone()).unwrap();
    registry.start();
    let search = |q| registry.search_job(Query::new(q), Default::default(), 10)();
    assert_eq!(search("Old").len(), 2);
    assert!(registry.replace(plugin(B, "Unknown")).is_err());
    assert_eq!(stops.load(Ordering::SeqCst), 0);
    let stale = registry.host(A);
    registry.replace(plugin(A, "New")).unwrap();
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert_eq!(registry.manifests()[0].name, "New");
    let version = registry.catalog_version();
    let old_job = queue.jobs.lock().unwrap().remove(0);
    std::thread::spawn(old_job).join().unwrap();
    stale.publish(vec![]);
    assert_eq!(registry.catalog_version(), version);
    assert!(search("Old").is_empty());
    assert!(search("Late").is_empty());
    assert_eq!(search("New").len(), 2);
    queue.run_last();
    assert_eq!(search("Late").len(), 1);
    assert_eq!(search("New")[0].item.key.as_str(), "command/New");
    drop(registry);
    assert_eq!(stops.load(Ordering::SeqCst), 2);
}
