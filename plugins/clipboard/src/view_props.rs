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
            assert_eq!(
                row.actions
                    .iter()
                    .map(|a| (a.title.as_ref(), a.shortcut))
                    .collect::<Vec<_>>(),
                [
                    ("Paste", None),
                    ("Copy", Some(Shortcut("cmd+enter"))),
                    ("Delete", Some(Shortcut("ctrl+x"))),
                    ("Delete All History", Some(Shortcut("ctrl+shift+x")))
                ]
            );
            let d = s.view.detail(&key).unwrap();
            assert_eq!(
                d.markdown,
                c.text
                    .as_deref()
                    .or(c.url.as_deref())
                    .unwrap_or(if kind == 2 { "/a/one\n/b/Two" } else { "" })
            );
            assert!(d.metadata.contains(&("Type".into(), ty.into())));
            assert!(d.metadata.contains(&("Source".into(), "writer".into())));
            assert!(d.metadata.contains(&("Last used".into(), "1m ago".into())));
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
        let files = || {
            std::fs::read_dir(s.dir.path().join("clipboard/images"))
                .unwrap()
                .count()
        };
        assert_eq!(files(), if private { 0 } else { 3 });
        match (&s.items()[0].icon, detail.image) {
            (Icon::Image(ImageSrc::File(path)), Some(ImageSrc::File(full))) if !private => {
                assert_eq!(path, &full);
                assert_eq!(std::fs::read(path).unwrap(), bytes.as_ref());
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
                let mut reader = png::Decoder::new(std::io::Cursor::new(data.as_ref()))
                    .read_info()
                    .unwrap();
                assert_eq!(reader.info().size(), (width.min(96), 1));
                let mut buf = vec![0; reader.output_buffer_size().unwrap()];
                reader.next_frame(&mut buf).unwrap();
                assert_eq!(
                    buf,
                    [value, value, value, 255].repeat(width.min(96) as usize)
                );
            }
            _ => panic!("wrong preview source"),
        }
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
    .runs(48)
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
                    .contains(&("Size".into(), format!("{} bytes", text.len())))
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
                .contains(&("Size".into(), "700 bytes".into()))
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
            .contains(&("Size".into(), "600 bytes".into()))
    );
}
