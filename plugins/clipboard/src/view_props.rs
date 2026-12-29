use super::*;
use std::{path::PathBuf, sync::atomic::AtomicI64};
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("clipboard");
type Work = Box<dyn FnOnce() + Send>;

struct Workers {
    dir: PathBuf,
    pending: Mutex<VecDeque<Work>>,
    emitted: Mutex<Vec<Effect>>,
}
impl Services for Workers {
    fn spawn(&self, job: Work) {
        self.pending.lock().unwrap().push_back(job)
    }
    fn emit(&self, id: PluginId, effects: Vec<Effect>) {
        assert_eq!(id, ID);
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

pub(super) struct Session {
    workers: Arc<Workers>,
    inner: Arc<Inner>,
    pub registry: Registry,
    pub view: Box<dyn View>,
    pub now: Arc<AtomicI64>,
    pub dir: tempfile::TempDir,
}
impl Session {
    pub fn open(dir: tempfile::TempDir, settings: Settings, time: i64) -> Self {
        let now = Arc::new(AtomicI64::new(time));
        let clock = now.clone();
        let plugin = Clipboard::with_clock(settings, move || clock.load(Ordering::Relaxed));
        let inner = plugin.0.clone();
        let workers = Arc::new(Workers {
            dir: dir.path().into(),
            pending: Mutex::default(),
            emitted: Mutex::default(),
        });
        let registry = Registry::new(vec![Arc::new(plugin)], workers.clone()).unwrap();
        registry.start();
        let view = registry
            .open(&CommandRef {
                plugin: ID,
                command: CommandId("history"),
            })
            .outcome
            .unwrap();
        let mut s = Self {
            inner,
            workers,
            registry,
            view,
            now,
            dir,
        };
        s.flush();
        s
    }
    fn drain(&mut self) -> Vec<Effect> {
        loop {
            let job = self.workers.pending.lock().unwrap().pop_front();
            let Some(job) = job else { break };
            job()
        }
        self.view.poll();
        std::mem::take(&mut *self.workers.emitted.lock().unwrap())
    }
    pub fn flush(&mut self) {
        assert!(self.drain().is_empty(), "unexpected worker effect")
    }
    pub fn capture(&mut self, c: Clip) {
        self.registry.dispatch(&Event::ClipboardChanged(c));
        self.flush();
    }
    pub fn sections(&self) -> &[Section] {
        let Screen::List { sections } = self.view.screen() else {
            panic!("history list")
        };
        sections
    }
    pub fn items(&self) -> Vec<&Item> {
        self.sections().iter().flat_map(|s| &s.items).collect()
    }
    pub fn toggle(&mut self, on: bool) {
        let hit = self
            .registry
            .search_job(Query::new("private"), Default::default(), 10)()
        .into_iter()
        .find(|h| h.item.plugin == ID)
        .unwrap();
        let action = hit.data.actions.primary();
        assert_eq!(
            action.title,
            format!("Turn Clipboard Incognito {}", if on { "On" } else { "Off" })
        );
        assert_eq!(hit.data.title, action.title);
        let Run::Plugin(p) = &action.run else {
            panic!("toggle")
        };
        assert!(
            matches!(self.registry.perform(&hit.item,p.clone()),Outcome::Done(e) if matches!(e.as_slice(),[Effect::Hud(_)]))
        );
        self.flush()
    }
    fn start(&mut self, p: Payload) -> Vec<Effect> {
        let Outcome::Done(e) = self.view.perform(p, &self.registry.host(ID)) else {
            panic!("action should finish")
        };
        e
    }
    pub fn run(&mut self, index: usize, name: &str) -> Vec<Effect> {
        let p = payload(self.items()[index], name);
        let mut effects = self.start(p);
        effects.extend(self.drain());
        effects
    }
}

fn assert_metadata_keys(detail: &Detail, expected: &[&str]) {
    assert_eq!(
        detail
            .metadata
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        expected,
        "exact metadata keys without date rows"
    );
}

fn payload(item: &Item, name: &str) -> Payload {
    let action = item.actions.iter().find(|a| a.title == name).unwrap();
    let Run::Plugin(p) = &action.run else {
        panic!("history action")
    };
    p.clone()
}

pub(super) fn image(width: u32, value: u8, wide: bool) -> Clip {
    let mut bytes = vec![];
    let mut enc = png::Encoder::new(&mut bytes, width, 1);
    let pixel = if wide {
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Sixteen);
        vec![value, value, value, value, value, value, 255, 255]
    } else {
        vec![value]
    };
    enc.write_header()
        .unwrap()
        .write_image_data(&pixel.repeat(width as usize))
        .unwrap();
    Clip {
        image_png: Some(bytes.into()),
        ..Default::default()
    }
}

#[tear_pbt::test]
fn published_actions() {
    let flag = || gens::constant_from([false, true]);
    let cases = gens::tuple((
        flag(),
        flag(),
        gens::usize_range(0..=4),
        gens::constant_from([1, 96, 97, 301]),
        gens::vec(gens::constant_from(["Paste", "Copy"]), 1..=4),
    ));
    let report = property(cases, |cx, (private, reopen, kind, width, actions)| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 100);
        assert_eq!(s.view.title(), "Clipboard History");
        assert_eq!(s.view.placeholder(), "Search clipboard…");
        if private {
            s.capture(Clip::text("public"));
            s.toggle(true)
        }
        let (mut c, title, query, label, ty) = match kind {
            0 => (
                Clip::text("  Héllo  \nSecond"),
                "Héllo".into(),
                "sECOND",
                "Text",
                "text",
            ),
            1 => (
                Clip {
                    html: Some("<b>Bold</b>".into()),
                    ..Clip::text("Bold")
                },
                "Bold".into(),
                "OLD",
                "Text",
                "text",
            ),
            2 => (
                Clip {
                    files: vec!["/a/one".into(), "/b/Two".into()],
                    ..Default::default()
                },
                "one, Two".into(),
                "tWo",
                "Files",
                "files",
            ),
            3 => (
                Clip {
                    url: Some("https://a.test".into()),
                    ..Default::default()
                },
                "https://a.test".into(),
                "TEST",
                "Link",
                "url",
            ),
            _ => (
                image(width, 42, false),
                format!("Image ({width}x1)"),
                "ImAg",
                "Image",
                "image",
            ),
        };
        cx.collect(if private { "incognito" } else { "saved" });
        cx.collect(ty);
        if c.html.is_some() {
            cx.collect("html")
        }
        c.source_app = Some("writer".into());
        s.capture(c.clone());
        if reopen && !private {
            cx.collect("reopen");
            s = Session::open(s.dir, Settings::default(), 100);
        }
        let key = s.items()[0].key.clone();
        for action in actions {
            cx.collect(action);
            cx.collect(format!("{label} {action} private={private}"));
            s.now.fetch_add(60, Ordering::Relaxed);
            s.capture(Clip::text("other"));
            assert_eq!(s.items()[1].key, key, "before bump");
            s.view.set_query(query);
            assert_eq!(s.items().len(), 1, "filtered");
            let row = s.items()[0];
            assert_eq!(row.key, key);
            assert_eq!(row.title, title);
            assert_eq!(row.sensitive.as_deref(), Some(label));
            assert_eq!(row.subtitle.as_deref(), Some("1m ago"));
            assert_eq!(
                row.accessories
                    .iter()
                    .any(|a| matches!(a,Accessory::Tag(t) if t=="Incognito")),
                private
            );
            assert!(
                row.accessories
                    .iter()
                    .any(|a| matches!(a,Accessory::Text(t) if t=="writer"))
            );
            assert_eq!(row.actions.primary().title, "Paste");
            let mut expected_actions = vec![("Paste", None), ("Copy", Some(Shortcut("cmd+enter")))];
            if matches!(kind, 0 | 1 | 3) {
                expected_actions.push(("Encrypt for GitHub User\u{2026}", Some(Shortcut("cmd+e"))));
            }
            expected_actions.push(("Delete", Some(Shortcut("ctrl+x"))));
            expected_actions.push(("Delete All History", Some(Shortcut("ctrl+shift+x"))));
            assert_eq!(
                row.actions
                    .iter()
                    .map(|a| (a.title.as_ref(), a.shortcut))
                    .collect::<Vec<_>>(),
                expected_actions
            );
            let d = s.view.detail(&key).unwrap();
            assert_eq!(
                d.markdown,
                c.text
                    .as_deref()
                    .or(c.url.as_deref())
                    .unwrap_or(if kind == 2 { "/a/one\n/b/Two" } else { "" })
            );
            assert!(d.metadata.contains(&Metadata::new("Type", ty)));
            assert!(d.metadata.contains(&Metadata::new("Source", "writer")));
            assert_metadata_keys(&d, &["Source", "Type", "Size"]);
            let p = payload(row, action);
            let mut effects = s.start(p);
            if (kind == 4 || c.html.is_some()) && !private {
                assert!(effects.is_empty(), "deferred saved payload");
                assert_eq!(s.workers.pending.lock().unwrap().len(), 1);
                assert_eq!(
                    s.view.detail(&key).unwrap().metadata,
                    d.metadata,
                    "no early bump"
                );
                effects = s.drain();
            } else {
                s.flush()
            }
            let out = match (action, effects.as_slice()) {
                ("Paste", [Effect::Paste(c)]) | ("Copy", [Effect::Copy(c)]) => c,
                _ => panic!("wrong clipboard effect"),
            };
            assert_eq!(out.text, c.text);
            assert_eq!(out.html, c.html);
            assert_eq!(out.files, c.files);
            assert_eq!(out.url, c.url);
            assert_eq!(out.source_app, c.source_app);
            assert_eq!(out.image_png, c.image_png);
            s.view.set_query("");
            assert_eq!(s.items()[0].key, key, "bump to top");
            assert_eq!(s.items()[0].subtitle.as_deref(), Some("Just now"));
        }
        if private {
            assert_eq!(s.sections()[0].title.as_deref(), Some("Incognito"));
            assert_eq!(s.sections()[1].title.as_deref(), Some("History"));
            assert_eq!(s.sections()[1].items[0].title, "public");
        }
        let stale = payload(s.items()[0], "Paste");
        assert!(s.run(0, "Delete").is_empty());
        assert_eq!(s.items().len(), 1 + usize::from(private));
        assert!(s.view.detail(&key).is_none());
        assert!(matches!(s.start(stale).as_slice(), [Effect::Hud(_)]));
        assert!(s.run(0, "Delete All History").is_empty());
        assert!(s.items().is_empty());
    })
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn pixel_identity() {
    let cases = gens::tuple((
        gens::constant_from([false, true]),
        gens::constant_from([1, 95, 96, 97, 256]),
        gens::constant_from([0u8, 1, 127, 255]),
        gens::constant_from([false, true]),
    ));
    let report = property(cases, |cx, (private, width, value, wide)| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 1);
        if private {
            s.toggle(true)
        }
        cx.collect(if private { "memory" } else { "disk" });
        cx.collect(if width > 96 { "scaled" } else { "native" });
        let first = image(width, value, wide);
        s.capture(first.clone());
        let key = s.items()[0].key.clone();
        s.capture(image(width, value.wrapping_add(1), wide));
        s.capture(image(width + 1, value, wide));
        s.capture(image(width, value, !wide));
        assert_eq!(s.items().len(), 3, "distinct pixels and dimensions");
        assert_eq!(s.items()[0].key, key, "equivalent image bumped");
        let detail = s.view.detail(&key).unwrap();
        let bytes = first.image_png.unwrap();
        let dir = s.dir.path().join("clipboard");
        for folder in ["images", "thumbnails"] {
            let count = std::fs::read_dir(dir.join(folder)).unwrap().count();
            assert_eq!(count, if private { 0 } else { 3 }, "{folder}");
        }
        let thumbnail: Arc<[u8]> = match (&s.items()[0].icon, detail.image) {
            (Icon::Image(ImageSrc::File(path)), Some(ImageSrc::File(full))) if !private => {
                assert_eq!(full.parent().unwrap(), dir.join("images"));
                assert_eq!(
                    *path,
                    dir.join("thumbnails").join(full.file_name().unwrap())
                );
                assert_eq!(std::fs::read(full).unwrap(), bytes.as_ref());
                std::fs::read(path).unwrap().into()
            }
            (
                Icon::Image(ImageSrc::Bytes { id, data }),
                Some(ImageSrc::Bytes {
                    id: full,
                    data: original,
                }),
            ) if private => {
                assert_ne!(*id, full);
                assert_eq!(original, bytes);
                data.clone()
            }
            _ => panic!("wrong preview source"),
        };
        let mut reader = png::Decoder::new(std::io::Cursor::new(thumbnail))
            .read_info()
            .unwrap();
        assert_eq!(reader.info().size(), (width.min(96), 1));
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buf).unwrap();
        assert_eq!(
            buf,
            [value, value, value, 255].repeat(width.min(96) as usize)
        );
        if !private {
            let Some(ImageSrc::File(path)) = s.view.detail(&key).unwrap().image else {
                unreachable!()
            };
            s.capture(Clip::text("newer"));
            let p = payload(s.items()[1], "Copy");
            assert!(s.start(p).is_empty());
            std::fs::remove_file(path).unwrap();
            assert!(matches!(s.drain().as_slice(), [Effect::Hud(_)]));
            assert_eq!(s.items()[1].key, key, "missing file cannot bump");
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

// A saved-image read is a separate job. A capture worker can finish while
// the read is still in flight. Its newer timestamp must survive the bump.
#[tear_pbt::test]
fn delayed_image_use_preserves_newer_capture() {
    let report = property(
        gens::tuple((
            gens::constant_from(["Copy", "Paste"]),
            gens::usize_range(1..=60),
        )),
        |cx, (action, delay)| {
            cx.collect(action);
            let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 0);
            let clip = image(1, 0, false);
            s.capture(clip.clone());
            let p = payload(s.items()[0], action);
            assert!(s.start(p).is_empty());
            s.now.store(delay as i64, Ordering::Relaxed);
            s.registry.dispatch(&Event::ClipboardChanged(clip));
            let capture = s.workers.pending.lock().unwrap().pop_back().unwrap();
            capture();
            assert_eq!(s.drain().len(), 1);
            s.now.fetch_add(30 * 86400, Ordering::Relaxed);
            s.registry.dispatch(&Event::PanelShown);
            s.flush();
            assert_eq!(s.items().len(), 1, "recapture still within retention");
        },
    )
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn bounded_history_view() {
    let cases = gens::tuple((
        gens::usize_range(0..=450),
        gens::usize_range(0..=250),
        gens::constant_from(["", "ROW", "even", "odd", "9", "absent"]),
    ));
    property(cases, |_, (count, private, query)| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 1);
        s.capture(Clip::text("seed"));
        let seed = s.inner.snapshot()[0].clone();
        let entries: Vec<_> = (0..count)
            .map(|i| {
                let mut e = seed.clone();
                e.id = if i < private {
                    format!("i{i}")
                } else {
                    i.to_string()
                };
                let title = format!("row {i} {}", if i % 2 == 0 { "even" } else { "odd" });
                e.search = title.clone().into();
                e.clip = Arc::new(Clip::text(title));
                e
            })
            .collect();
        let q = query.to_lowercase();
        let expected = entries
            .iter()
            .filter(|e| e.clip.text.as_ref().unwrap().contains(&q))
            .take(200)
            .map(|e| e.id.clone())
            .collect::<Vec<_>>();
        *s.inner.snapshot() = Arc::new(entries);
        s.view.poll();
        s.view.set_query(query);
        let actual = s
            .items()
            .iter()
            .map(|i| i.key.as_str().to_owned())
            .collect::<Vec<_>>();
        assert!(actual.len() <= view::VIEW_LIMIT);
        assert_eq!(actual, expected);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn bounded_saved_payload() {
    let cases = gens::tuple((
        gens::usize_range(321..=7000),
        gens::constant_from(["a", "界", "🙂"]),
        gens::constant_from([false, true]),
    ));
    property(cases, |_, (len, ch, rich)| {
        let text = format!("Header\n{}", ch.repeat(len));
        let html = rich.then(|| format!("<p>{text}</p>"));
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 1);
        s.capture(Clip {
            html: html.clone(),
            ..Clip::text(&text)
        });
        for reopen in [false, true] {
            if reopen {
                s = Session::open(s.dir, Settings::default(), 1);
            }
            let key = s.items()[0].key.clone();
            s.view.selected(Some(&key));
            s.flush();
            let detail = s.view.detail(&key).unwrap();
            assert_eq!(
                detail.markdown,
                if text.len() <= 8192 {
                    text.clone()
                } else {
                    format!("{}…", &text[..text.floor_char_boundary(8192)])
                }
            );
            assert!(
                detail
                    .metadata
                    .contains(&Metadata::new("Size", format!("{} bytes", text.len())))
            );
            for action in ["Copy", "Paste"] {
                let effects = s.run(0, action);
                let clip = match (action, effects.as_slice()) {
                    ("Copy", [Effect::Copy(c)]) | ("Paste", [Effect::Paste(c)]) => c,
                    _ => panic!("missing full payload"),
                };
                assert_eq!(clip.text.as_ref(), Some(&text));
                assert_eq!(clip.html, html);
                let snapshot = s.inner.snapshot();
                let e = &snapshot[0];
                assert!(e.clip.html.is_none());
                assert!(e.clip.text.as_ref().unwrap().capacity() <= store::PREVIEW_LIMIT);
                assert!(e.search.len() <= store::SEARCH_LIMIT);
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn delayed_detail_follows_selection() {
    let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 1);
    s.capture(Clip {
        html: Some("<b>short</b>".into()),
        ..Clip::text("short")
    });
    let short = s.items()[0].key.clone();
    s.capture(Clip::text("a".repeat(600)));
    let a = s.items()[0].key.clone();
    s.capture(Clip::text("b".repeat(700)));
    let b = s.items()[0].key.clone();
    {
        let _busy = s.inner.store.lock().unwrap();
        s.view.selected(Some(&short));
        assert_eq!(s.view.detail(&short).unwrap().markdown, "short");
        s.view.selected(Some(&a));
        s.view.selected(Some(&b));
        s.view.selected(Some(&b));
        let detail = s.view.detail(&b).unwrap();
        assert_eq!(
            detail.markdown,
            format!("{}…", "b".repeat(store::PREVIEW_LIMIT))
        );
        assert!(
            detail
                .metadata
                .contains(&Metadata::new("Size", "700 bytes"))
        );
    }
    let mut jobs = std::mem::take(&mut *s.workers.pending.lock().unwrap());
    assert_eq!(jobs.len(), 2);
    jobs.pop_back().unwrap()();
    assert!(s.view.poll());
    jobs.pop_front().unwrap()();
    assert!(!s.view.poll());
    assert_eq!(s.view.detail(&b).unwrap().markdown, "b".repeat(700));
    assert!(s.view.detail(&a).unwrap().markdown.ends_with('…'));

    // A completed request can also become stale before the next poll.
    s.view.selected(Some(&a));
    let job = s.workers.pending.lock().unwrap().pop_front().unwrap();
    job();
    s.view.selected(Some(&b));
    assert!(!s.view.poll());
    assert!(s.workers.pending.lock().unwrap().is_empty());
    assert_eq!(s.view.detail(&b).unwrap().markdown, "b".repeat(700));

    // Delete the row while the view still has the earlier snapshot.
    s.view.selected(Some(&a));
    s.inner
        .store
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .update(Job::Delete(a.as_str().into()), &Settings::default())
        .unwrap();
    s.flush();
    let fallback = s.view.detail(&a).unwrap();
    assert!(fallback.markdown.ends_with('…'));
    assert!(
        fallback
            .metadata
            .contains(&Metadata::new("Size", "600 bytes"))
    );
}

#[derive(Clone, Copy, Debug)]
enum DetailAction {
    Select(Option<usize>),
    RunJob(usize),
    Poll,
    Delete(usize),
    DropStore,
    Replace,
}

#[tear_pbt::test]
fn deferred_detail_state_machine() {
    use DetailAction::*;

    struct Spec {
        key: ItemKey,
        full_text: String,
        truncated: bool,
        compact_fallback: String,
        full_preview: String,
    }

    enum PendingJob {
        Detail { entry_idx: usize, req_id: u64 },
        PluginStart,
    }

    let action = gens::constant_from([
        Select(None),
        Select(None),
        Select(Some(0)),
        Select(Some(0)),
        Select(Some(1)),
        Select(Some(1)),
        Select(Some(1)),
        Select(Some(1)),
        Select(Some(1)),
        Select(Some(2)),
        Select(Some(2)),
        Select(Some(2)),
        Select(Some(2)),
        Select(Some(2)),
        Select(Some(3)),
        Select(Some(3)),
        Select(Some(3)),
        Select(Some(3)),
        RunJob(0),
        RunJob(0),
        RunJob(0),
        RunJob(0),
        RunJob(0),
        RunJob(1),
        RunJob(1),
        RunJob(1),
        RunJob(1),
        RunJob(2),
        RunJob(2),
        RunJob(2),
        RunJob(3),
        RunJob(3),
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Poll,
        Delete(1),
        Delete(2),
        Delete(3),
        DropStore,
        Replace,
    ]);
    let report = property(gens::vec(action, 10..=30), |cx, actions| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 1);
        let inputs = [
            (
                Clip {
                    html: Some("<b>short</b>".into()),
                    ..Clip::text("short")
                },
                "short".to_owned(),
                false,
            ),
            (Clip::text("a".repeat(600)), "a".repeat(600), true),
            (Clip::text("b".repeat(700)), "b".repeat(700), true),
            (Clip::text("界".repeat(3000)), "界".repeat(3000), true),
        ];
        let entries: Vec<Spec> = inputs
            .into_iter()
            .map(|(clip, full_text, truncated)| {
                s.capture(clip);
                let key = s.items()[0].key.clone();
                let compact_fallback = if truncated {
                    format!(
                        "{}…",
                        &full_text[..full_text.floor_char_boundary(store::PREVIEW_LIMIT)]
                    )
                } else {
                    full_text.clone()
                };
                let full_preview = if full_text.len() <= 8 * 1024 {
                    full_text.clone()
                } else {
                    format!("{}…", &full_text[..full_text.floor_char_boundary(8 * 1024)])
                };
                Spec {
                    key,
                    full_text,
                    truncated,
                    compact_fallback,
                    full_preview,
                }
            })
            .collect();
        assert_eq!(s.items().len(), entries.len());

        let mut selected: Option<usize> = None;
        let mut cached: Option<usize> = None;
        let mut deleted = vec![false; entries.len()];
        let mut store_dropped = false;
        let mut replaced = false;
        let mut pending_meta: VecDeque<PendingJob> = VecDeque::new();
        let mut next_req = 0u64;
        let mut active_req: Option<(usize, u64)> = None;
        let mut completed_live: Option<usize> = None;

        for step in actions {
            match step {
                Select(target) => {
                    let before = s.workers.pending.lock().unwrap().len();
                    s.view.selected(target.map(|i| &entries[i].key));
                    let after = s.workers.pending.lock().unwrap().len();
                    let spawned = after - before;
                    if replaced {
                        assert_eq!(spawned, 0, "replaced view must not spawn detail jobs");
                        selected = target;
                        active_req = None;
                        completed_live = None;
                    } else if target == selected {
                        assert_eq!(spawned, 0, "reselecting same entry spawns no job");
                    } else {
                        selected = target;
                        active_req = None;
                        completed_live = None;
                        match target {
                            None => {
                                cx.collect("select-none");
                                assert_eq!(spawned, 0, "clearing selection spawns no job");
                            }
                            Some(i) if !entries[i].truncated => {
                                cx.collect("select-short");
                                assert_eq!(spawned, 0, "short text spawns no detail job");
                            }
                            Some(i) => {
                                if entries[i].full_text.len() > 8 * 1024 {
                                    cx.collect("select-over-8k");
                                } else {
                                    cx.collect("select-truncated");
                                }
                                let should_spawn = cached != Some(i);
                                assert_eq!(
                                    spawned,
                                    usize::from(should_spawn),
                                    "truncated selection must spawn iff entry is not cached"
                                );
                                if should_spawn {
                                    let req_id = next_req;
                                    next_req += 1;
                                    pending_meta.push_back(PendingJob::Detail {
                                        entry_idx: i,
                                        req_id,
                                    });
                                    active_req = Some((i, req_id));
                                } else {
                                    cx.collect("select-cached");
                                }
                            }
                        }
                    }
                }
                RunJob(choice) => {
                    let job = {
                        let mut pending = s.workers.pending.lock().unwrap();
                        if pending.is_empty() {
                            None
                        } else {
                            let pos = choice % pending.len();
                            let meta = pending_meta.remove(pos).unwrap();
                            Some((pending.remove(pos).unwrap(), meta))
                        }
                    };
                    if let Some((job, meta)) = job {
                        job();
                        match meta {
                            PendingJob::Detail { entry_idx, req_id } => {
                                if active_req == Some((entry_idx, req_id)) {
                                    active_req = None;
                                    if replaced {
                                        cx.collect("run-after-replace");
                                    } else if store_dropped {
                                        cx.collect("run-dropped-store");
                                    } else if deleted[entry_idx] {
                                        cx.collect("run-deleted");
                                    } else {
                                        cx.collect("run-live");
                                        completed_live = Some(entry_idx);
                                    }
                                } else {
                                    cx.collect("run-stale");
                                }
                            }
                            PendingJob::PluginStart => {
                                cx.collect("run-replaced-start");
                            }
                        }
                    }
                }
                Poll => {
                    let changed = s.view.poll();
                    if replaced {
                        cx.collect("poll-after-replace");
                        assert!(!changed, "replaced view poll must return false");
                    } else if let Some(loaded_idx) = completed_live.take() {
                        cx.collect("poll-loaded");
                        assert!(changed, "poll must report change after live detail load");
                        if cached.is_some_and(|prev| prev != loaded_idx) {
                            cx.collect("cache-evict");
                        }
                        cached = Some(loaded_idx);
                    } else {
                        cx.collect("poll-noop");
                        assert!(
                            !changed,
                            "poll must not report change for stale or unavailable detail load"
                        );
                    }
                }
                Delete(idx) => {
                    if !deleted[idx]
                        && let Some(store) = s.inner.store.lock().unwrap().as_mut()
                    {
                        cx.collect("delete");
                        store
                            .update(
                                Job::Delete(entries[idx].key.as_str().into()),
                                &Settings::default(),
                            )
                            .unwrap();
                        deleted[idx] = true;
                    }
                }
                DropStore => {
                    if s.inner.store.lock().unwrap().take().is_some() {
                        cx.collect("drop-store");
                    }
                    store_dropped = true;
                }
                Replace => {
                    if !replaced {
                        cx.collect("replace");
                        let before = s.workers.pending.lock().unwrap().len();
                        let clock = s.now.clone();
                        let next =
                            Arc::new(Clipboard::with_clock(Settings::default(), move || {
                                clock.load(Ordering::Relaxed)
                            }));
                        s.registry.replace(next).unwrap();
                        let after = s.workers.pending.lock().unwrap().len();
                        assert_eq!(
                            after - before,
                            1,
                            "replacement starts the new clipboard plugin"
                        );
                        pending_meta.push_back(PendingJob::PluginStart);
                        replaced = true;
                        store_dropped = true;
                        completed_live = None;
                    }
                }
            }

            assert!(s.workers.emitted.lock().unwrap().is_empty());
            assert_eq!(pending_meta.len(), s.workers.pending.lock().unwrap().len());

            if replaced {
                assert!(
                    s.items().is_empty(),
                    "replaced view must expose an empty list"
                );
                for entry in &entries {
                    assert!(
                        s.view.detail(&entry.key).is_none(),
                        "replaced view must return None for old keys"
                    );
                }
            } else {
                for (idx, entry) in entries.iter().enumerate() {
                    let detail = s
                        .view
                        .detail(&entry.key)
                        .expect("detail must exist for every snapshot entry");
                    assert!(
                        detail.metadata.contains(&Metadata::new(
                            "Size",
                            format!("{} bytes", entry.full_text.len())
                        )),
                        "size metadata must always match full text length"
                    );
                    let expected_markdown = if cached == Some(idx) {
                        &entry.full_preview
                    } else {
                        &entry.compact_fallback
                    };
                    assert_eq!(
                        detail.markdown, *expected_markdown,
                        "detail markdown must match exact cache or compact fallback state"
                    );
                }
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn image_filename_display_contract() {
    struct Case {
        name: &'static str,
        image: bool,
        files: Vec<PathBuf>,
        text: Option<String>,
        url: Option<String>,
        markdown: String,
        // Pre-load markdown for saved/reopened deferred (compacted) cases;
        // None means the pending markdown is the final markdown.
        pending: Option<String>,
        filename: Option<&'static str>,
    }
    impl Case {
        fn new(
            name: &'static str,
            image: bool,
            files: &[&str],
            text: Option<&str>,
            url: Option<&str>,
            markdown: &str,
            filename: Option<&'static str>,
        ) -> Self {
            Self {
                name,
                image,
                files: files.iter().map(PathBuf::from).collect(),
                text: text.map(Into::into),
                url: url.map(Into::into),
                markdown: markdown.into(),
                pending: None,
                filename,
            }
        }
        fn deferred(mut self, pending: &str) -> Self {
            self.pending = Some(pending.into());
            self
        }
    }
    let long_prose = format!("Edited /shots/one.png before posting {}", "x".repeat(400));
    let long_duplicate = format!("/shots/one.png\n/shots/two.png{}", "\n".repeat(400));
    let url = Some("https://example.test/pic");
    let both = &["/shots/one.png", "/shots/two.png"][..];
    let one = &["/shots/one.png"][..];
    let cases = vec![
        Case::new(
            "image duplicate text",
            true,
            both,
            Some("/shots/one.png\n/shots/two.png"),
            None,
            "",
            Some("one.png, two.png"),
        ),
        Case::new(
            "image duplicate text trailing CRLF",
            true,
            both,
            Some("/shots/one.png\n/shots/two.png\r\n"),
            None,
            "",
            Some("one.png, two.png"),
        ),
        Case::new(
            "image files only",
            true,
            one,
            None,
            None,
            "",
            Some("one.png"),
        ),
        Case::new(
            "image duplicate text with url",
            true,
            one,
            Some("/shots/one.png"),
            url,
            "https://example.test/pic",
            Some("one.png"),
        ),
        Case::new(
            "image files with url only",
            true,
            one,
            None,
            url,
            "https://example.test/pic",
            Some("one.png"),
        ),
        Case::new(
            "image genuine prose mentioning path",
            true,
            both,
            Some("Edited /shots/one.png before posting"),
            None,
            "Edited /shots/one.png before posting",
            Some("one.png, two.png"),
        ),
        Case::new(
            "image path first line with caption",
            true,
            one,
            Some("/shots/one.png\ncaption"),
            None,
            "/shots/one.png\ncaption",
            Some("one.png"),
        ),
        Case::new(
            "image path-like text without files",
            true,
            &[],
            Some("/shots/one.png"),
            None,
            "/shots/one.png",
            None,
        ),
        Case::new(
            "image url without files",
            true,
            &[],
            None,
            url,
            "https://example.test/pic",
            None,
        ),
        Case::new(
            "image unusable filename mixed",
            true,
            &["/shots/one.png", "/"],
            Some("/shots/one.png\n/"),
            None,
            "",
            Some("one.png"),
        ),
        Case::new(
            "image no usable filename",
            true,
            &["/"],
            Some("/"),
            None,
            "",
            None,
        ),
        Case::new(
            "files entry keeps paths",
            false,
            &["/a/Notes.txt", "/b/README"],
            None,
            None,
            "/a/Notes.txt\n/b/README",
            None,
        ),
        Case::new(
            "text entry keeps path-like text",
            false,
            &[],
            Some("/shots/one.png"),
            None,
            "/shots/one.png",
            None,
        ),
        Case::new(
            "long image duplicate text",
            true,
            both,
            Some(&long_duplicate),
            None,
            "",
            Some("one.png, two.png"),
        )
        .deferred(""),
        Case::new(
            "long image duplicate text with url",
            true,
            both,
            Some(&long_duplicate),
            url,
            "https://example.test/pic",
            Some("one.png, two.png"),
        )
        .deferred("https://example.test/pic"),
        Case::new(
            "long image genuine prose",
            true,
            one,
            Some(&long_prose),
            None,
            &long_prose,
            Some("one.png"),
        )
        .deferred(""),
    ];
    let check_filename = |detail: &Detail, case: &Case| {
        assert_metadata_keys(
            detail,
            if case.filename.is_some() {
                &["Source", "Type", "Size", "Filename"]
            } else {
                &["Source", "Type", "Size"]
            },
        );
        let rows: Vec<_> = detail
            .metadata
            .iter()
            .filter(|row| row.key == "Filename")
            .collect();
        match case.filename {
            Some(expected) => {
                assert_eq!(rows.len(), 1, "exactly one Filename row");
                assert_eq!(
                    detail.metadata.last(),
                    Some(&Metadata::new("Filename", expected).sensitive()),
                    "Filename row is sensitive and last"
                );
            }
            None => assert!(rows.is_empty(), "no Filename row"),
        }
    };
    let report = property(
        gens::tuple((
            gens::usize_range(0..=cases.len() - 1),
            gens::constant_from([0, 1, 2]),
        )),
        |cx, (index, storage)| {
            let case = &cases[index];
            cx.collect(case.name);
            cx.collect(["saved", "incognito", "reopened"][storage]);
            let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 100);
            if storage == 1 {
                s.toggle(true);
            }
            let clip = Clip {
                text: case.text.clone(),
                url: case.url.clone(),
                files: case.files.clone(),
                image_png: case.image.then(|| image(1, 42, false).image_png.unwrap()),
                ..Default::default()
            };
            s.capture(clip.clone());
            if storage == 2 {
                s = Session::open(s.dir, Settings::default(), 100);
            }
            let key = s.items()[0].key.clone();
            let before = s.view.detail(&key).unwrap();
            // Incognito entries are never compacted, so their pending
            // markdown is already the final markdown.
            let expected_pending = match (&case.pending, storage) {
                (Some(pending), 0 | 2) => pending.as_str(),
                _ => case.markdown.as_str(),
            };
            assert_eq!(
                before.markdown, expected_pending,
                "detail markdown before deferred load"
            );
            check_filename(&before, case);
            s.view.selected(Some(&key));
            s.flush();
            let detail = s.view.detail(&key).unwrap();
            assert_eq!(
                detail.markdown, case.markdown,
                "detail markdown after flush"
            );
            check_filename(&detail, case);
            let effects = s.run(0, "Copy");
            let out = match effects.as_slice() {
                [Effect::Copy(out)] => out,
                _ => panic!("copy payload"),
            };
            assert_eq!(out.text, clip.text, "copy keeps text");
            assert_eq!(out.url, clip.url, "copy keeps url");
            assert_eq!(out.files, clip.files, "copy keeps files");
            assert_eq!(out.image_png, clip.image_png, "copy keeps image");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn contextual_message_action() {
    // kind: 0 plain, 1 armored, 2 url, 3 files, 4 image, 5 BEGIN without END.
    let cases = gens::tuple((
        gens::constant_from([false, true]),
        gens::constant_from([false, true]),
        gens::usize_range(0..=5),
        gens::constant_from([false, true]),
        gens::constant_from([false, true]),
    ));
    let report = property(cases, |cx, (private, reopen, kind, long, padded)| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 100);
        if private {
            s.toggle(true);
        }
        cx.collect(if private { "incognito" } else { "saved" });
        cx.collect(if long { "long" } else { "short" });
        cx.collect(format!("kind={kind}"));
        let pad = if long { "x".repeat(400) } else { "tail".to_owned() };
        let prefix = if padded { " \n\t" } else { "" };
        let (clip, expected_text, expected_title) = match kind {
            0 => {
                let text = format!("{prefix}hello-{pad}");
                (Clip::text(text.clone()), Some(text), Some("Encrypt for GitHub User\u{2026}"))
            }
            1 => {
                let text = format!(
                    "{prefix}-----BEGIN AGE ENCRYPTED FILE-----\n{pad}\n-----END AGE ENCRYPTED FILE-----"
                );
                (Clip::text(text.clone()), Some(text), Some("Decrypt Message"))
            }
            2 => {
                let url = format!("https://example.test/{pad}");
                (Clip { url: Some(url.clone()), ..Default::default() }, Some(url), Some("Encrypt for GitHub User\u{2026}"))
            }
            3 => (Clip { files: vec!["/a/one".into()], ..Default::default() }, None, None),
            5 => {
                let text = format!("{prefix}-----BEGIN AGE ENCRYPTED FILE-----\n{pad}");
                (Clip::text(text.clone()), Some(text), Some("Encrypt for GitHub User\u{2026}"))
            }
            _ => (image(1, 7, false), None, None),
        };
        s.capture(clip);
        if reopen && !private {
            cx.collect("reopen");
            s = Session::open(s.dir, Settings::default(), 100);
        }
        let item = s.items()[0].clone();
        let mut titles = vec!["Paste", "Copy"];
        titles.extend(expected_title);
        titles.extend(["Delete", "Delete All History"]);
        assert_eq!(
            item.actions.iter().map(|a| a.title.as_ref()).collect::<Vec<_>>(),
            titles,
            "message action position"
        );
        let drain_pushed = |s: &mut Session, mut pushed: Box<dyn View>| {
            for _ in 0..8 {
                loop {
                    let job = s.workers.pending.lock().unwrap().pop_front();
                    let Some(job) = job else { break };
                    job();
                }
                if !pushed.poll() {
                    break;
                }
            }
            assert!(s.workers.emitted.lock().unwrap().is_empty(), "message emits nothing");
            pushed
        };
        let used = |s: &Session| {
            s.inner.snapshot().iter().find(|e| e.id == item.key.as_str()).unwrap().used
        };
        if let Some(title) = expected_title {
            let entry = s
                .inner
                .snapshot()
                .iter()
                .find(|e| e.id == item.key.as_str())
                .unwrap()
                .clone();
            // The form never shows the text, so exact loading is proven on the
            // loader the perform closure runs; the screen asserts stay secret-free.
            assert_eq!(
                view::load_message_text(&s.inner, &entry),
                expected_text,
                "exact full message text"
            );
            let action = item.actions.iter().find(|a| a.title == title).unwrap();
            assert_eq!(action.shortcut, Some(Shortcut("cmd+e")), "message shortcut");
            let p = payload(&item, title);
            s.now.fetch_add(60, Ordering::Relaxed);
            let before = used(&s);
            let Outcome::Push(pushed) = s.view.perform(p.clone(), &s.registry.host(ID)) else {
                panic!("message action pushes a view");
            };
            let mut pushed = drain_pushed(&mut s, pushed);
            assert_eq!(pushed.take_query(), None, "history text is not offered as a query");
            let Screen::Form(form) = pushed.screen() else {
                panic!("loaded text opens its form stage");
            };
            let want_field = if kind == 1 { "key_path" } else { "username" };
            assert_eq!(form.fields.len(), 1, "one prompt field");
            assert_eq!(form.fields[0].id, want_field, "prompt field for stage");
            if kind == 1 {
                assert!(form.fields[0].error.is_some(), "malformed armor shows an inline error");
            } else {
                assert!(form.fields[0].error.is_none(), "prompt field is clean");
            }
            let visible = format!("{:?}", form.fields);
            assert!(!visible.contains(&pad), "message text stays out of the form");
            assert_eq!(used(&s), before, "message action does not bump");
            if long && !private && kind <= 1 {
                *s.inner.store.lock().unwrap() = None;
                assert_eq!(view::load_message_text(&s.inner, &entry), None, "unavailable saved text loads nothing");
                let Outcome::Push(pushed) = s.view.perform(p.clone(), &s.registry.host(ID)) else {
                    panic!("message action pushes a view");
                };
                let mut pushed = drain_pushed(&mut s, pushed);
                assert_eq!(pushed.take_query(), None, "failed load is not offered as a query");
                let Screen::List { sections } = pushed.screen() else {
                    panic!("unavailable load shows an error list");
                };
                let error = &sections[0].items[0];
                assert_eq!(
                    (error.key.as_str(), error.title.as_str(), error.subtitle.as_deref()),
                    (
                        "error",
                        "Couldn't load that text",
                        Some("Go back and try again.")
                    ),
                    "visible load error"
                );
            } else {
                assert!(s.run(0, "Delete").is_empty(), "delete setup");
                assert!(
                    matches!(s.view.perform(p, &s.registry.host(ID)), Outcome::Done(e) if matches!(e.as_slice(), [Effect::Hud(_)])),

                    "stale message payload"
                );
            }
        } else {
            let forged = Payload(format!("message:{}", item.key.as_str()).into());
            assert!(
                matches!(s.view.perform(forged, &s.registry.host(ID)), Outcome::Done(e) if matches!(e.as_slice(), [Effect::Hud(_)])),
                "ineligible message payload"
            );
        }
    })
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
