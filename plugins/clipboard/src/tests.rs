use super::*;
use rusqlite::Connection;
use std::{path::PathBuf, sync::atomic::AtomicI64};
use tempfile::TempDir;

const ID: PluginId = PluginId("clipboard");
struct TestServices {
    dir: PathBuf,
    defer_next: AtomicBool,
    pending: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    emitted: Mutex<Vec<Effect>>,
}
impl TestServices {
    fn new(dir: &std::path::Path) -> Self {
        Self {
            dir: dir.into(),
            defer_next: AtomicBool::new(false),
            pending: Mutex::default(),
            emitted: Mutex::default(),
        }
    }
    fn finish(&self) -> Vec<Effect> {
        assert!(self.emitted.lock().unwrap().is_empty());
        let worker = self
            .pending
            .lock()
            .unwrap()
            .take()
            .expect("scheduled worker");
        worker();
        std::mem::take(&mut *self.emitted.lock().unwrap())
    }
}
impl Services for TestServices {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        if self.defer_next.swap(false, Ordering::Relaxed) {
            *self.pending.lock().unwrap() = Some(job);
        } else {
            job()
        }
    }
    fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {
        assert_eq!(plugin, ID);
        self.emitted.lock().unwrap().extend(effects);
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
fn toggle_item(registry: &Registry) -> Hit {
    registry.search_job(Query::new("private"), Default::default(), 10)()
        .into_iter()
        .find(|h| h.item.plugin == ID)
        .expect("published incognito toggle")
}
fn run_toggle(registry: &Registry) {
    let hit = toggle_item(registry);
    let action = hit.data.actions.primary();
    assert_eq!(action.title, hit.data.title);
    let Run::Plugin(payload) = &action.run else {
        panic!()
    };
    let result = registry.perform(&hit.item, payload.clone());
    assert!(matches!(result,Outcome::Done(e) if matches!(e.as_slice(),[Effect::Hud(_)])));
}
struct Test {
    services: Arc<TestServices>,
    registry: Registry,
    clock: Arc<AtomicI64>,
    view: Box<dyn View>,
    dir: TempDir,
}
impl Test {
    fn new(settings: Settings) -> Self {
        Self::open(crate::test_support::test_dir(), settings, 100)
    }
    fn open(dir: TempDir, settings: Settings, time: i64) -> Self {
        let clock = Arc::new(AtomicI64::new(time));
        let now = clock.clone();
        let plugin = Clipboard::with_clock(settings, move || now.load(Ordering::Relaxed));
        let services = Arc::new(TestServices::new(dir.path()));
        let registry = Registry::new(vec![Arc::new(plugin)], services.clone()).unwrap();
        registry.start();
        let view = registry
            .open(&CommandRef {
                plugin: ID,
                command: CommandId("history"),
            })
            .outcome
            .unwrap();
        Self {
            services,
            registry,
            clock,
            view,
            dir,
        }
    }
    fn capture(&mut self, c: Clip) {
        self.clock.fetch_add(1, Ordering::Relaxed);
        self.registry.dispatch(&Event::ClipboardChanged(c));
        self.view.poll();
    }
    fn sections(&self) -> &[Section] {
        let Screen::List { sections } = self.view.screen() else {
            panic!()
        };
        sections
    }
    fn titles(&self) -> Vec<&str> {
        self.sections()
            .iter()
            .flat_map(|s| s.items.iter().map(|i| i.title.as_str()))
            .collect()
    }
    fn action(&mut self, item_title: &str, title: &str) -> Vec<Effect> {
        let item = self
            .sections()
            .iter()
            .rev()
            .flat_map(|s| &s.items)
            .find(|i| i.title == item_title)
            .expect("published item");
        let action = item
            .actions
            .iter()
            .find(|a| a.title == title)
            .expect("published action");
        let shortcut = match title {
            "Paste" => {
                assert_eq!(item.actions.primary().title, "Paste");
                None
            }
            "Copy" => Some(Shortcut("cmd+enter")),
            "Delete" => Some(Shortcut("ctrl+x")),
            "Delete All History" => Some(Shortcut("ctrl+shift+x")),
            "Encrypt for GitHub User\u{2026}" | "Decrypt Message" => Some(Shortcut("cmd+e")),
            _ => panic!("unexpected action"),
        };
        assert_eq!(action.shortcut, shortcut);
        let Run::Plugin(payload) = action.run.clone() else {
            panic!()
        };
        self.clock.fetch_add(1, Ordering::Relaxed);
        let Outcome::Done(mut effects) = self.view.perform(payload, &self.registry.host(ID)) else {
            panic!()
        };
        self.view.poll();
        effects.append(&mut self.services.emitted.lock().unwrap());
        effects
    }
    fn start_image_action(&mut self, title: &str) {
        self.services.defer_next.store(true, Ordering::Relaxed);
        assert!(self.action("Image (1x1)", title).is_empty());
    }
    fn toggle(&mut self) {
        let before = toggle_item(&self.registry);
        let expected = match before.data.title.as_str() {
            "Turn Clipboard Incognito On" => "Turn Clipboard Incognito Off",
            "Turn Clipboard Incognito Off" => "Turn Clipboard Incognito On",
            _ => panic!("unexpected toggle"),
        };
        run_toggle(&self.registry);
        assert_eq!(toggle_item(&self.registry).data.title, expected);
        assert!(self.view.poll());
    }
    fn db(&self) -> Connection {
        Connection::open(self.dir.path().join("clipboard/history.sqlite3")).unwrap()
    }
    fn rows(&self) -> Vec<(i64, i64)> {
        self.db()
            .prepare("SELECT created_at,last_used_at FROM history ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }
    fn images(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("clipboard/images"))
            .unwrap()
            .count()
    }
}
fn image(alpha: bool) -> Clip {
    let mut bytes = vec![];
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(if alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        encoder
            .write_header()
            .unwrap()
            .write_image_data(if alpha {
                &[10, 20, 30, 255]
            } else {
                &[10, 20, 30]
            })
            .unwrap();
    }
    Clip {
        image_png: Some(bytes.into()),
        ..Default::default()
    }
}

#[test]
fn dedup_and_actions() {
    let mut t = Test::new(Settings::default());
    assert!(!t.view.poll());
    t.capture(Clip::text("first"));
    t.capture(Clip::text("second"));
    t.capture(Clip {
        source_app: Some("other".into()),
        ..Clip::text("first")
    });
    assert_eq!(t.titles(), ["first", "second"]);
    assert_eq!(t.rows(), [(101, 103), (102, 102)]);
    assert!(
        matches!(&t.action("second","Paste")[..],[Effect::Paste(c)] if c.text.as_deref()==Some("second"))
    );
    assert_eq!(t.titles(), ["second", "first"]);
    assert!(
        matches!(&t.action("first","Copy")[..],[Effect::Copy(c)] if c.text.as_deref()==Some("first"))
    );
    assert_eq!(t.rows(), [(101, 105), (102, 104)]);
    assert!(t.action("first", "Delete").is_empty());
    assert_eq!(t.titles(), ["second"]);
    assert!(t.action("second", "Delete All History").is_empty());
    assert!(t.rows().is_empty());
}

#[test]
fn pixels_retention_and_restart() {
    let settings = || Settings {
        max_entries: Some(2),
        max_age_days: 1,
        ..Default::default()
    };
    let mut t = Test::new(settings());
    t.capture(image(false));
    t.capture(image(true));
    assert_eq!(t.rows(), [(101, 102)]);
    assert_eq!(t.images(), 1);
    t.capture(Clip::text("a"));
    t.capture(Clip::text("b"));
    assert_eq!(t.images(), 0);
    t.capture(image(true));
    let mut t = Test::open(t.dir, settings(), 105);
    assert_eq!(t.titles(), ["Image (1x1)", "b"]);
    let detail = t.view.detail(&t.sections()[0].items[0].key).unwrap();
    assert!(matches!(detail.image,Some(ImageSrc::File(path)) if path.exists()));
    t.clock.store(86505, Ordering::Relaxed);
    t.capture(Clip::text("new"));
    assert_eq!(t.images(), 0);
    assert_eq!(t.titles(), ["new"]);
    t.capture(image(true));
    let t = Test::open(t.dir, settings(), 200000);
    assert!(t.rows().is_empty());
    assert_eq!(t.images(), 0);
}

#[test]
fn private_isolation() {
    let mut t = Test::new(Settings::default());
    t.capture(Clip::text("saved"));
    t.toggle();
    t.capture(Clip::text("saved"));
    t.capture(image(true));
    t.capture(Clip::text("saved"));
    assert_eq!(t.titles(), ["saved", "Image (1x1)", "saved"]);
    assert_eq!(t.sections()[0].title.as_deref(), Some("Incognito"));
    assert_eq!(t.sections()[1].title.as_deref(), Some("History"));
    assert!(
        matches!(&t.action("Image (1x1)","Copy")[..],[Effect::Copy(c)] if c.image_png.is_some())
    );
    assert_eq!(t.titles()[0], "Image (1x1)");
    t.action("saved", "Paste");
    assert_eq!(t.rows(), [(101, 101)]);
    assert_eq!(t.images(), 0);
    let mut t = Test::open(t.dir, Settings::default(), 110);
    assert_eq!(t.titles(), ["saved"]);
    t.capture(Clip::text("temporary"));
    assert_eq!(t.rows(), [(101, 101)]);
    t.toggle();
    assert_eq!(t.titles(), ["saved"]);
    t.capture(Clip::text("normal"));
    assert_eq!(t.rows().len(), 2);
    t.toggle();
    t.capture(image(true));
    t.action("Image (1x1)", "Delete All History");
    assert!(t.titles().is_empty());
    assert!(t.rows().is_empty());
}

#[test]
fn settings_and_exclusions() {
    let settings: Settings = serde_json::from_str(r#"{"ignore_apps":["secret"]}"#).unwrap();
    assert_eq!(settings.max_age_days, 30);
    assert_eq!(settings.max_entries, None);
    assert!(serde_json::from_str::<Settings>(r#"{"unknown":0}"#).is_err());
    let mut t = Test::new(settings);
    t.capture(Clip::text(""));
    t.capture(Clip::text("x".repeat(1024 * 1024 + 1)));
    t.capture(Clip {
        concealed: true,
        ..Clip::text("private")
    });
    t.capture(Clip {
        source_app: Some("secret".into()),
        ..image(true)
    });
    assert!(t.rows().is_empty());
    assert_eq!(t.images(), 0);
}

#[test]
fn precedence_and_search() {
    let mut t = Test::new(Settings::default());
    let mut c = Clip::text("alpha\nsecond line");
    t.capture(c.clone());
    c.url = Some("https://example.com".into());
    t.capture(c.clone());
    c.files = vec!["/a/Notes.txt".into(), "/b/README".into()];
    t.capture(c.clone());
    c.files.reverse();
    t.capture(c.clone());
    c.image_png = image(true).image_png;
    t.capture(c);
    assert_eq!(
        t.titles(),
        [
            "Image (1x1)",
            "README, Notes.txt",
            "Notes.txt, README",
            "https://example.com",
            "alpha"
        ]
    );
    for (q, n) in [
        ("SECOND", 5),
        ("Image", 1),
        ("EXAMPLE", 4),
        ("notes", 3),
        ("missing", 0),
    ] {
        t.view.set_query(q);
        assert_eq!(t.titles().len(), n);
    }
    t.view.set_query("");
    t.action("Image (1x1)", "Delete");
    assert_eq!(t.images(), 0);
}

#[test]
fn queued_events_keep_their_capture_mode() {
    type Task = Box<dyn FnOnce() + Send>;
    struct Deferred(PathBuf, Mutex<Vec<Task>>);
    impl Services for Deferred {
        fn spawn(&self, job: Task) {
            self.1.lock().unwrap().push(job);
        }
        fn wake(&self) {}
        fn data_dir(&self) -> PathBuf {
            self.0.clone()
        }
        fn cache_dir(&self) -> PathBuf {
            unreachable!()
        }
    }
    let dir = crate::test_support::test_dir();
    let services = Arc::new(Deferred(dir.path().into(), Mutex::default()));
    let registry = Registry::new(
        vec![Arc::new(Clipboard::with_clock(Settings::default(), || 100))],
        services.clone(),
    )
    .unwrap();
    let drain = || {
        let task = services.1.lock().unwrap().pop().unwrap();
        task();
        assert!(services.1.lock().unwrap().is_empty());
    };
    registry.start();
    drain();
    let toggle = || run_toggle(&registry);
    registry.dispatch(&Event::ClipboardChanged(Clip::text("before")));
    toggle();
    registry.dispatch(&Event::ClipboardChanged(Clip::text("secret")));
    toggle();
    registry.dispatch(&Event::ClipboardChanged(Clip::text("after")));
    drain();
    let db = Connection::open(dir.path().join("clipboard/history.sqlite3")).unwrap();
    let values: String = db
        .query_row(
            "SELECT group_concat(text, ',' ORDER BY sequence DESC) FROM history",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(values, "after,before");
}

#[test]
fn saved_images_read_on_worker_and_emit_effects() {
    let mut t = Test::new(Settings::default());
    let original = image(false);
    let bytes = original.image_png.clone().unwrap();
    t.capture(original);
    let detail = t.view.detail(&t.sections()[0].items[0].key).unwrap();
    assert!(
        detail
            .metadata
            .contains(&Metadata::new("Size", format!("{} bytes", bytes.len())))
    );
    let Some(ImageSrc::File(path)) = detail.image else {
        panic!()
    };
    let replacement = image(true).image_png.unwrap();
    assert_ne!(bytes, replacement);
    t.start_image_action("Paste");
    assert_eq!(t.rows(), [(101, 101)]);
    std::fs::write(&path, &replacement).unwrap();
    assert!(
        matches!(t.services.finish().as_slice(), [Effect::Paste(c)] if c.image_png.as_ref()==Some(&replacement))
    );
    assert_eq!(t.rows(), [(101, 102)]);

    let mut t = Test::open(t.dir, Settings::default(), 110);
    let detail = t.view.detail(&t.sections()[0].items[0].key).unwrap();
    assert!(detail.metadata.contains(&Metadata::new(
        "Size",
        format!("{} bytes", replacement.len())
    )));
    t.start_image_action("Copy");
    std::fs::write(&path, &bytes).unwrap();
    assert!(
        matches!(t.services.finish().as_slice(), [Effect::Copy(c)] if c.image_png.as_ref()==Some(&bytes))
    );
    assert_eq!(t.rows(), [(101, 111)]);
    let before = t.rows();
    std::fs::remove_file(path).unwrap();
    for action in ["Paste", "Copy"] {
        t.start_image_action(action);
        assert!(matches!(t.services.finish().as_slice(), [Effect::Hud(_)]));
    }
    assert_eq!(t.rows(), before);
}

#[test]
fn sensitive_labels_and_safe_accessories() {
    let mut t = Test::new(Settings::default());
    for private in [false, true] {
        if private {
            t.toggle();
        }
        for mut clip in [
            Clip::text("secret"),
            image(true),
            Clip {
                url: Some("https://secret.example".into()),
                ..Clip::default()
            },
            Clip {
                files: vec!["/secret.txt".into()],
                ..Clip::default()
            },
        ] {
            clip.source_app = Some("org.example".into());
            t.capture(clip);
        }
    }
    assert_eq!(t.sections().len(), 2);
    for section in t.sections() {
        let labels: Vec<_> = section
            .items
            .iter()
            .map(|item| item.sensitive.as_deref().unwrap())
            .collect();
        assert_eq!(labels, ["Files", "Link", "Image", "Text"]);
        for item in &section.items {
            assert_eq!(item.subtitle.as_deref(), Some("Just now"));
            let accessories = item.accessories.as_slice();
            if section.title.as_deref() == Some("Incognito") {
                assert!(
                    matches!(accessories,[Accessory::Tag(tag),Accessory::Text(source)] if tag=="Incognito" && source=="org.example")
                );
            } else {
                assert!(matches!(accessories,[Accessory::Text(source)] if source=="org.example"));
            }
        }
    }
}

#[test]
fn saved_snapshots_exclude_png_bytes() {
    let dir = crate::test_support::test_dir();
    let settings = Settings::default();
    let open = || Store::open(dir.path().into(), &settings, 100).unwrap();
    let mut store = open();
    store
        .update(Job::Capture(image(true), 100), &settings)
        .unwrap();
    assert!(store.snapshot()[0].clip.image_png.is_none());
    drop(store);
    let mut store = open();
    assert!(store.snapshot()[0].clip.image_png.is_none());
    store.update(Job::Toggle(true), &settings).unwrap();
    store
        .update(Job::Capture(image(true), 101), &settings)
        .unwrap();
    let snapshot = store.snapshot();
    assert!(snapshot[0].clip.image_png.is_some());
    assert!(snapshot[0].path.is_none());
    assert!(snapshot[1].clip.image_png.is_none());
}

#[test]
fn missing_images_do_not_consume_retention_slots() {
    let mut t = Test::new(Settings::default());
    t.capture(Clip::text("keep"));
    t.capture(image(false));
    let Some(ImageSrc::File(path)) = t.view.detail(&t.sections()[0].items[0].key).unwrap().image
    else {
        panic!()
    };
    std::fs::remove_file(path).unwrap();
    let t = Test::open(
        t.dir,
        Settings {
            max_entries: Some(1),
            ..Default::default()
        },
        110,
    );
    assert_eq!(t.titles(), ["keep"]);
    assert_eq!(t.rows(), [(101, 101)]);
}

#[test]
fn retention_on_capture_panel_and_view_open() {
    let mut t = Test::new(Settings {
        max_age_days: 1,
        max_entries: Some(1),
        ..Default::default()
    });
    t.capture(Clip::text("saved"));
    t.toggle();
    t.capture(Clip::text("older"));
    t.capture(Clip::text("newer"));
    assert_eq!(t.titles(), ["newer", "saved"]);
    t.clock.store(86_503, Ordering::Relaxed);
    t.registry.dispatch(&Event::PanelShown);
    assert!(t.view.poll());
    assert_eq!(t.titles(), ["newer"]);
    assert!(t.rows().is_empty());
    t.clock.fetch_add(1, Ordering::Relaxed);
    t.view = t
        .registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("history"),
        })
        .outcome
        .unwrap();
    assert!(t.titles().is_empty());
    t.capture(Clip::text("expires"));
    t.clock.fetch_add(86_400, Ordering::Relaxed);
    t.capture(Clip::text("fresh"));
    assert_eq!(t.titles(), ["fresh"]);
}

#[test]
fn rejected_spawn_releases_drainer() {
    struct RejectFirst(PathBuf, AtomicBool);
    impl Services for RejectFirst {
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
            if !self.1.swap(false, Ordering::Relaxed) {
                job()
            }
        }
        fn wake(&self) {}
        fn data_dir(&self) -> PathBuf {
            self.0.clone()
        }
        fn cache_dir(&self) -> PathBuf {
            unreachable!()
        }
    }
    let dir = crate::test_support::test_dir();
    let registry = Registry::new(
        vec![Arc::new(Clipboard::new(Settings::default()))],
        Arc::new(RejectFirst(dir.path().into(), AtomicBool::new(true))),
    )
    .unwrap();
    registry.start();
    assert!(!dir.path().join("clipboard/history.sqlite3").exists());
    registry.dispatch(&Event::ClipboardChanged(Clip::text("accepted")));
    let view = registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("history"),
        })
        .outcome
        .unwrap();
    let Screen::List { sections } = view.screen() else {
        panic!()
    };
    assert_eq!(sections[0].items[0].title, "accepted");
}

#[test]
fn failed_toggle_save_keeps_session_private_and_warns() {
    let mut t = Test::new(Settings::default());
    t.db()
        .execute_batch(
            "CREATE TRIGGER reject_flag BEFORE UPDATE ON settings
        BEGIN SELECT RAISE(FAIL, 'settings locked'); END;",
        )
        .unwrap();
    t.toggle();
    let hit = toggle_item(&t.registry);
    assert_eq!(hit.data.title, "Turn Clipboard Incognito Off");
    assert_eq!(hit.data.subtitle.as_deref(), Some("Setting not saved"));
    t.capture(image(true));
    assert_eq!(t.titles(), ["Image (1x1)"]);
    assert_eq!(t.images(), 0);
    assert!(t.rows().is_empty());
    t.db().execute_batch("DROP TRIGGER reject_flag").unwrap();
    t.toggle();
    assert!(toggle_item(&t.registry).data.subtitle.is_none());
    assert!(t.titles().is_empty());
}

#[cfg(unix)]
#[test]
fn private_storage_modes_and_upgrade() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let mut t = Test::new(Settings::default());
    t.capture(image(true));
    let dir = t.dir.path().join("clipboard");
    let images = dir.join("images");
    let png = fs::read_dir(&images)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(png.extension().unwrap(), "png");
    assert_eq!(t.images(), 1);
    let paths = [
        (dir.clone(), 0o700),
        (images, 0o700),
        (png, 0o600),
        (dir.join("history.sqlite3"), 0o600),
    ];
    let check = || {
        for (path, mode) in &paths {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                *mode
            );
        }
    };
    check();
    for (path, _) in &paths {
        fs::set_permissions(path, fs::Permissions::from_mode(0o777)).unwrap();
    }
    let reopened = Test::open(t.dir, Settings::default(), 110);
    assert_eq!(reopened.images(), 1);
    check();
}

#[test]
fn capture_ignores_custom_and_drops_only_oversized_html() {
    let mut t = Test::new(Settings::default());
    for private in [false, true] {
        if private {
            t.toggle();
        }
        let text = if private { "private" } else { "normal" };
        t.capture(Clip {
            custom: vec![("org.nspasteboard.TransientType".into(), Arc::default())],
            html: Some("a".repeat(TEXT_LIMIT + 1)),
            ..Clip::text(text)
        });
        assert!(matches!(t.action(text,"Copy").as_slice(),
            [Effect::Copy(c)] if c.custom.is_empty() && c.html.is_none() && c.text.as_deref()==Some(text)));
    }
    assert_eq!(
        t.db()
            .query_row("SELECT count(html) FROM history", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn bounded_unicode_search_and_preview_preserve_full_copy() {
    let mut t = Test::new(Settings::default());
    let text = format!("Header\n{}needle", "界".repeat(24000));
    t.capture(Clip::text(&text));
    let mut t = Test::open(t.dir, Settings::default(), 110);
    let detail = t.view.detail(&t.sections()[0].items[0].key).unwrap();
    assert!(detail.markdown.ends_with('…'));
    assert!(detail.markdown.len() <= 8192 + 3);
    assert!(
        detail
            .metadata
            .contains(&Metadata::new("Size", format!("{} bytes", text.len())))
    );
    t.view.set_query("needle");
    assert!(t.titles().is_empty());
    t.view.set_query("HEADER");
    assert!(
        matches!(t.action("Header","Copy").as_slice(),[Effect::Copy(c)] if c.text.as_ref()==Some(&text))
    );
}

#[test]
fn poisoned_snapshot_recovers_but_poisoned_store_stops_capture() {
    let dir = crate::test_support::test_dir();
    let plugin = Arc::new(Clipboard::new(Settings::default()));
    let registry = Registry::new(
        vec![plugin.clone()],
        Arc::new(TestServices::new(dir.path())),
    )
    .unwrap();
    registry.start();
    let inner = plugin.0.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = inner.snapshot.lock().unwrap();
            panic!("poison snapshot");
        })
        .join()
        .is_err()
    );
    registry.dispatch(&Event::ClipboardChanged(Clip::text("accepted")));
    assert_eq!(plugin.0.snapshot().len(), 1);
    let inner = plugin.0.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = inner.store.lock().unwrap();
            panic!("poison store");
        })
        .join()
        .is_err()
    );
    registry.dispatch(&Event::ClipboardChanged(Clip::text("skip")));
    assert_eq!(plugin.0.snapshot().len(), 1);
    let db = Connection::open(dir.path().join("clipboard/history.sqlite3")).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM history", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn private_thumbnails_are_downscaled_and_saved_previews_stay_files() {
    let mut t = Test::new(Settings::default());
    t.toggle();
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 384, 192);
        encoder.set_color(png::ColorType::Rgba);
        let pixels = [255, 0, 0, 255, 0, 0, 255, 255].repeat(384 * 192 / 2);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    let png: Arc<[u8]> = bytes.into();
    let clip = Clip {
        image_png: Some(png.clone()),
        ..Default::default()
    };
    t.capture(clip.clone());
    let item = &t.sections()[0].items[0];
    let Icon::Image(ImageSrc::Bytes { id, data }) = &item.icon else {
        panic!("expected in-memory thumbnail")
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(data.as_ref()))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (96, 48));
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&p| p == [128, 0, 128, 255])
    );
    let Some(ImageSrc::Bytes {
        id: preview_id,
        data: preview,
    }) = t.view.detail(&item.key).unwrap().image
    else {
        panic!("expected in-memory preview")
    };
    assert_ne!(*id, preview_id);
    assert!(Arc::ptr_eq(&preview, &png));
    assert_eq!(t.view.original_image(&item.key), None);
    let thumbnail = data.clone();
    assert_eq!(t.images(), 0);
    assert!(t.rows().is_empty());

    t.toggle();
    t.capture(clip);
    let item = &t.sections()[0].items[0];
    let Icon::Image(ImageSrc::File(path)) = &item.icon else {
        panic!("expected saved thumbnail")
    };
    assert_eq!(std::fs::read(path).unwrap(), thumbnail.as_ref());
    let Some(ImageSrc::File(full)) = t.view.detail(&item.key).unwrap().image else {
        panic!("expected saved preview")
    };
    assert_ne!(path, &full);
    assert_eq!(t.view.original_image(&item.key), Some(full.as_path()));
    assert_eq!(std::fs::read(full).unwrap(), png.as_ref());
    let hash = path.file_stem().unwrap().to_str().unwrap();
    assert_eq!(preview_id, u64::from_str_radix(&hash[..16], 16).unwrap());
    assert_eq!(t.images(), 1);
}

#[tear_pbt::test]
fn restart_repairs_corrupt_thumbnails_and_falls_back_to_original() {
    use std::{fs, io::Cursor};
    use tear_pbt::prelude::*;

    enum Cache {
        Garbage,
        Truncated,
        Blocked,
        Valid,
    }
    let cases = gens::tuple((
        gens::constant_from([1, 96, 97, 192]),
        gens::usize_range(0..=3),
    ));
    property(cases, |_, (width, offset)| {
        let mut t = Test::new(Settings::default());
        let mut expected = Vec::new();
        let mut caches = [
            Cache::Garbage,
            Cache::Truncated,
            Cache::Blocked,
            Cache::Valid,
        ];
        caches.rotate_left(offset);
        for (value, damage) in (0..).zip(caches) {
            let clip = super::view_props::image(width, value, false);
            t.capture(clip.clone());
            let item = &t.sections()[0].items[0];
            let Icon::Image(ImageSrc::File(cache)) = &item.icon else {
                panic!("expected saved thumbnail")
            };
            let Some(ImageSrc::File(full)) = t.view.detail(&item.key).unwrap().image else {
                panic!("expected saved preview")
            };
            assert_ne!(cache, &full);
            let bytes = fs::read(cache).unwrap();
            match damage {
                Cache::Garbage => fs::write(cache, b"not a PNG").unwrap(),
                Cache::Truncated => {
                    let idat = bytes.windows(4).position(|w| w == b"IDAT").unwrap();
                    let truncated = &bytes[..idat + 5];
                    let mut reader = png::Decoder::new(Cursor::new(truncated))
                        .read_info()
                        .unwrap();
                    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
                    assert!(reader.next_frame(&mut pixels).is_err());
                    fs::write(cache, truncated).unwrap();
                }
                Cache::Blocked => {
                    fs::remove_file(cache).unwrap();
                    fs::create_dir(cache).unwrap();
                }
                Cache::Valid => {}
            }
            let repaired = (!matches!(damage, Cache::Blocked)).then(|| (cache.clone(), bytes));
            expected.push((item.key.clone(), full, clip, repaired));
        }
        t.capture(Clip::text("newest"));
        t = Test::open(t.dir, Settings::default(), 110);
        let items = &t.sections()[0].items;
        assert_eq!(items.len(), 5);
        assert_eq!(t.view.original_image(&items[0].key), None);
        for (key, full, clip, repaired) in expected {
            let item = items.iter().find(|item| item.key == key).unwrap();
            let row = if let Some((cache, bytes)) = &repaired {
                assert_eq!(&fs::read(cache).unwrap(), bytes);
                cache
            } else {
                &full
            };
            assert!(matches!(&item.icon, Icon::Image(ImageSrc::File(p)) if p == row));
            assert_eq!(t.view.original_image(&key), Some(full.as_path()));
            assert!(
                matches!(t.view.detail(&key).unwrap().image, Some(ImageSrc::File(p)) if p == full)
            );
            assert_eq!(fs::read(full).unwrap(), clip.image_png.as_deref().unwrap());
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn restart_drops_corrupt_thumbnail_when_original_cannot_be_decoded() {
    use std::fs;

    let mut t = Test::new(Settings::default());
    t.capture(image(true));
    let item = &t.sections()[0].items[0];
    let Icon::Image(ImageSrc::File(cache)) = &item.icon else {
        panic!("expected saved thumbnail")
    };
    let full = t.view.original_image(&item.key).unwrap().to_owned();
    let key = item.key.clone();
    assert_ne!(cache, &full);
    fs::write(cache, b"broken thumbnail").unwrap();
    let cache = cache.clone();
    fs::write(&full, b"broken original").unwrap();

    let reopened = Test::open(t.dir, Settings::default(), 102);
    let row = &reopened.sections()[0].items[0];
    assert_eq!(row.key, key);
    assert!(matches!(&row.icon, Icon::Image(ImageSrc::File(p)) if p == &full));
    assert_eq!(reopened.view.original_image(&row.key), Some(full.as_path()));
    assert_eq!(fs::read(full).unwrap(), b"broken original");
    assert!(!cache.exists());
}

#[test]
fn restart_backfills_missing_thumbnail_and_cleans_up_orphans() {
    use std::fs;

    let mut t = Test::new(Settings::default());
    let clip = super::view_props::image(192, 42, false);
    t.capture(clip.clone());
    let key = t.sections()[0].items[0].key.clone();
    let Some(ImageSrc::File(full)) = t.view.detail(&key).unwrap().image else {
        panic!("expected saved preview")
    };
    let dir = t.dir.path().join("clipboard/thumbnails");
    let thumbnail = dir.join(full.file_name().unwrap());
    let orphan = dir.join("orphan.png");
    let expected = fs::read(&thumbnail).unwrap();
    fs::rename(&thumbnail, &orphan).unwrap();

    for now in [102, 103] {
        t = Test::open(t.dir, Settings::default(), now);
        let item = &t.sections()[0].items[0];
        assert_eq!(item.key, key);
        assert!(matches!(&item.icon, Icon::Image(ImageSrc::File(p)) if p == &thumbnail));
        assert!(matches!(t.view.detail(&key).unwrap().image, Some(ImageSrc::File(p)) if p == full));
        assert_eq!(fs::read(&thumbnail).unwrap(), expected);
        assert_eq!(fs::read(&full).unwrap(), clip.image_png.as_deref().unwrap());
        assert!(!orphan.exists());
    }
    assert!(t.action("Image (192x1)", "Delete").is_empty());
    assert!(!thumbnail.exists());
    assert!(!full.exists());
    let reopened = Test::open(t.dir, Settings::default(), 105);
    assert!(reopened.rows().is_empty());
}

// Reparse through core and bridge the two clipboard field types to Serde.
pub(super) fn decode_settings(fields: &[(&str, SettingValue)]) -> Settings {
    use sigil_core::{config_file, settings::set_value};
    let dir = test_support::test_dir();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[plugins.clipboard]\n").unwrap();
    config_file::edit(&path, |doc| {
        let table = doc["plugins"]["clipboard"].as_table_mut().unwrap();
        for (key, value) in fields {
            set_value(table, key, value);
        }
        Ok(())
    })
    .unwrap();
    let mut section = serde_json::Map::new();
    config_file::edit(&path, |doc| {
        let table = doc["plugins"]["clipboard"].as_table().unwrap();
        assert_eq!(table.len(), fields.len());
        for (key, item) in table.iter() {
            let value = if let Some(n) = item.as_integer() {
                serde_json::Value::from(n)
            } else {
                item.as_array()
                    .unwrap()
                    .iter()
                    .map(|s| serde_json::Value::from(s.as_str().unwrap()))
                    .collect()
            };
            section.insert(key.to_owned(), value);
        }
        Ok(())
    })
    .unwrap();
    Settings::deserialize(serde_json::Value::Object(section)).unwrap()
}

#[test]
fn settings_schema_round_trips_toml() {
    use sigil_core::settings::validate;
    let schema = settings_schema();
    assert_eq!(schema.fields.len(), 3);
    let fields = schema
        .fields
        .iter()
        .map(|field| {
            validate(&schema, &field.key, &field.default).unwrap();
            assert!(validate(&schema, &format!("{}_", field.key), &field.default).is_err());
            (field.key.as_str(), field.default.clone())
        })
        .collect::<Vec<_>>();
    let actual = decode_settings(&fields);
    let expected = Settings::default();
    assert_eq!(actual.max_age_days, expected.max_age_days);
    assert_eq!(actual.max_entries, expected.max_entries);
    assert_eq!(actual.ignore_apps, expected.ignore_apps);

    let fields = [
        ("max_age_days", SettingValue::Integer(7)),
        ("max_entries", SettingValue::Integer(42)),
        (
            "ignore_apps",
            SettingValue::List(vec!["org.example".into()]),
        ),
    ];
    for (key, value) in &fields {
        validate(&schema, key, value).unwrap();
    }
    let actual = decode_settings(&fields);
    assert_eq!(actual.max_age_days, 7);
    assert_eq!(actual.max_entries, Some(42));
    assert_eq!(actual.ignore_apps, ["org.example"]);
}

#[test]
fn replacement_discards_private_history_and_restores_mode() {
    let mut t = Test::new(Settings::default());
    t.toggle();
    t.capture(Clip::text("private"));
    assert_eq!(t.titles(), ["private"]);
    t.registry
        .replace(Arc::new(Clipboard::with_clock(Settings::default(), || 110)))
        .unwrap();
    assert!(!t.view.poll());
    assert!(t.titles().is_empty());
    t.view = t
        .registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("history"),
        })
        .outcome
        .unwrap();
    assert!(t.titles().is_empty());
    t.capture(Clip::text("still private"));
    assert_eq!(t.sections()[0].title.as_deref(), Some("Incognito"));
    assert!(t.rows().is_empty());
}

#[test]
fn replacement_preserves_pending_incognito_request() {
    let mut t = Test::new(Settings::default());
    t.services.defer_next.store(true, Ordering::Relaxed);
    t.registry.dispatch(&Event::PanelShown);
    run_toggle(&t.registry);
    let settings = Settings {
        max_entries: Some(10),
        ..Settings::default()
    };
    t.registry
        .replace(Arc::new(Clipboard::with_clock(settings, || 110)))
        .unwrap();
    t.view = t
        .registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("history"),
        })
        .outcome
        .unwrap();
    t.capture(Clip::text("private after replacement"));
    assert!(t.services.finish().is_empty());
    assert_eq!(
        toggle_item(&t.registry).data.title,
        "Turn Clipboard Incognito Off"
    );
    assert_eq!(t.sections()[0].title.as_deref(), Some("Incognito"));
    assert_eq!(t.titles(), ["private after replacement"]);
    assert!(t.rows().is_empty());
}

#[test]
fn replacement_discards_queued_capture() {
    let mut t = Test::new(Settings::default());
    t.services.defer_next.store(true, Ordering::Relaxed);
    t.capture(Clip::text("queued"));
    t.registry
        .replace(Arc::new(Clipboard::with_clock(Settings::default(), || 110)))
        .unwrap();
    assert!(t.services.finish().is_empty());
    assert!(t.rows().is_empty());
    assert!(!t.view.poll());
    assert!(t.titles().is_empty());
    t.view = t
        .registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("history"),
        })
        .outcome
        .unwrap();
    t.capture(Clip::text("new"));
    assert_eq!(t.titles(), ["new"]);
}

#[test]
fn replacement_cancels_pending_image_effect() {
    let mut t = Test::new(Settings::default());
    t.capture(image(true));
    t.start_image_action("Copy");
    t.registry
        .replace(Arc::new(Clipboard::with_clock(Settings::default(), || 110)))
        .unwrap();
    assert!(t.services.finish().is_empty());
    assert_eq!(t.rows(), [(101, 101)]);
}
