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
fn clipboard_size_units() {
    let cases = gens::constant_from([
        (0, "0 bytes"),
        (1, "1 byte"),
        (999, "999 bytes"),
        (1_000, "1.0 KB"),
        (1_001, "1.0 KB"),
        (1_299, "1.3 KB"),
        (999_999, "1000.0 KB"),
        (1_000_000, "1.0 MB"),
        (1_000_001, "1.0 MB"),
        (2_560_000, "2.6 MB"),
    ]);
    property(cases, |_, (size, expected)| {
        assert_eq!(view::bytes(size), expected);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn masked_clipboard_rows() {
    let cases = gens::tuple((
        gens::usize_range(0..=16),
        gens::constant_from([
            None,
            Some("com.apple.screencaptureui"),
            Some("fake.screencaptureui"),
        ]),
        gens::constant_from(["secret", "秘密", "🔒"]),
        gens::constant_from([false, true]),
    ));
    let report = property(cases, |cx, (kind, source, secret, private)| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 100);
        if private {
            s.toggle(true);
        }
        let mut clip = Clip::text(secret);
        let (label, symbol) = match kind {
            0 => {
                clip.image_png = image(97, 42, false).image_png;
                clip.files.push(secret.into());
                if source == Some("com.apple.screencaptureui") {
                    ("Screenshot", "screenshot")
                } else {
                    ("Image", "image")
                }
            }
            1 => {
                clip.files.push(secret.into());
                clip.url = Some(format!("https://example.org/{secret}"));
                ("Files", "files")
            }
            2 => {
                clip.url = Some(format!("https://example.org/{secret}"));
                ("URL", "link")
            }
            3 => {
                clip = Clip::text(format!("https://example.org/{secret}"));
                ("URL", "link")
            }
            4 => {
                clip = Clip::text(format!("[{{\"key\":\"{secret}\"}}]"));
                ("JSON", "json")
            }
            5 => {
                clip = Clip::text(format!("$ git show {secret}"));
                ("Shell command", "terminal")
            }
            6 => {
                clip = Clip::text(format!("fn run() {{\n    print!(\"{secret}\");\n}}"));
                ("Code snippet", "code")
            }
            14 => {
                clip = Clip::text(format!("const name = \"{secret}\";"));
                ("Code snippet", "code")
            }
            15 => {
                clip = Clip::text(format!("[\r\n\"{secret}\"\r\n]\r\n"));
                ("JSON", "json")
            }
            16 => {
                clip = Clip::text(format!("git status\r\n  $ cargo test {secret}\r\n"));
                ("Shell command", "terminal")
            }
            _ => {
                clip = Clip::text(match kind {
                    7 => format!("{{invalid:{secret}}}"),
                    8 => format!("https://example.org/ path/{secret}"),
                    9 => format!("git status\nmessage:{secret}"),
                    10 => format!("[\"{}{secret}\"]", "x".repeat(16384)),
                    12 => "\u{1b}".into(),
                    13 => " \n\t".into(),
                    _ => secret.to_string(),
                });
                ("Plain text", "text")
            }
        };
        cx.collect(label);
        clip.source_app = source.map(str::to_owned);
        let measure = match kind {
            0 => "97 × 1".into(),
            1 => "1 file".into(),
            2 | 3 => format!("{} characters", 20 + secret.chars().count()),
            4 | 5 | 14 => "1 line".into(),
            6 | 15 => "3 lines".into(),
            9 | 13 | 16 => "2 lines".into(),
            11 if secret == "🔒" => "1 character".into(),
            12 => "1 character".into(),
            _ => format!("{} characters", clip.text.as_ref().unwrap().chars().count()),
        };
        let size = clip.image_png.as_ref().map(|data| data.len());
        let chars = clip
            .url
            .as_ref()
            .or(clip.text.as_ref())
            .unwrap()
            .chars()
            .count();
        s.capture(clip);
        if !private {
            s = Session::open(s.dir, Settings::default(), 100);
        }
        s.now.fetch_add(3600, Ordering::Relaxed);
        s.view.set_query("");
        let row = s.items()[0];
        assert_eq!(row.sensitive.as_deref(), Some(label));
        let mask = row.masked_row.as_ref().unwrap();
        assert_eq!(mask.source.as_deref(), source);
        assert_eq!(mask.symbol, symbol);
        assert_eq!(mask.summary, measure);
        assert_eq!(row.subtitle.as_deref(), Some("1h ago"));
        if kind != 0 {
            assert!(matches!(row.icon, Icon::Symbol(s) if s == symbol));
        }
        let metadata = s.view.detail(&row.key).unwrap().metadata;
        assert!(metadata.iter().all(|(_, value)| !value.contains(secret)));
        let fields: Vec<_> = metadata
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            fields[..2],
            [
                ("Source", source.unwrap_or("Unknown")),
                ("Copied", "1h ago")
            ]
        );
        let extra = &fields[2..];
        match kind {
            0 => assert_eq!(
                extra,
                [
                    ("Dimensions", "97 × 1"),
                    ("Format", "PNG"),
                    ("Size", format!("{} bytes", size.unwrap()).as_str())
                ]
            ),
            1 => assert!(extra.is_empty()),
            4 | 15 => assert_eq!(
                extra,
                [
                    ("Language", "JSON"),
                    ("Lines", if kind == 4 { "1" } else { "3" })
                ]
            ),
            5 | 16 => assert_eq!(
                extra,
                [
                    ("Language", "Shell"),
                    ("Lines", if kind == 5 { "1" } else { "2" })
                ]
            ),
            6 | 14 => assert_eq!(extra, [("Lines", if kind == 6 { "3" } else { "1" })]),
            9 | 13 => assert_eq!(
                extra,
                [("Characters", chars.to_string().as_str()), ("Lines", "2")]
            ),
            _ => assert_eq!(extra, [("Characters", chars.to_string().as_str())]),
        };
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn path_presentation() {
    let cases = gens::tuple((
        gens::constant_from(["/", "~/"]),
        gens::constant_from([
            "secret.mobileprovision",
            "秘密.PDF",
            "foo.secret",
            ".env",
            "file.pdf  ",
        ]),
        gens::constant_from([0, 85, 321, 8192]),
        gens::constant_from([false, true]),
        gens::constant_from([1, 60]),
    ));
    property(cases, |_, (root, name, length, private, delay)| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 100);
        if private { s.toggle(true); }
        let prefix = if length == 321 { "deep/".repeat(70) } else { String::new() };
        let folder = format!("{root}Users/{prefix}Private Folder/");
        let padding = if length == 8192 { length - folder.len() - name.len() } else { length };
        let filename = format!("{}{name}", "x".repeat(padding));
        let path = format!("{folder}{filename}");
        s.capture(Clip::text(&path));
        if !private { s = Session::open(s.dir, Settings::default(), 100); }
        s.view.set_query("private folder");
        let row = s.items()[0];
        let key = row.key.clone();
        assert_eq!(row.title, filename);
        assert_eq!(row.sensitive.as_deref(), Some("File path"));
        let mask = row.masked_row.as_ref().unwrap();
        assert_eq!(mask.summary, "File path");
        assert_eq!(mask.symbol, "files");
        assert!(matches!(row.icon, Icon::Symbol("files")));
        let detail = s.view.detail(&key).unwrap();
        let mut expected = vec![("Source".into(), "Unknown".into()), ("Copied".into(), "Just now".into())];
        match name {
            "secret.mobileprovision" => expected.push(("File type".into(), "Provisioning profile".into())),
            "秘密.PDF" => expected.push(("File type".into(), "PDF".into())),
            _ => (),
        }
        assert_eq!(detail.metadata, expected);
        assert_eq!(s.view.private_metadata(&key), [("Parent folder".into(), "Private Folder".into())]);
        if !private && path.len() > store::PREVIEW_LIMIT {
            assert_eq!(detail.markdown, format!("{}…", &path[..path.floor_char_boundary(store::PREVIEW_LIMIT)]));
        } else {
            assert_eq!(detail.markdown, path);
        }
        s.view.selected(Some(&key));
        s.flush();
        let loaded = s.view.detail(&key).unwrap();
        assert_eq!(loaded.markdown, path);
        assert_eq!(loaded.metadata, expected);
        s.now.fetch_add(delay, Ordering::Relaxed);
        assert!(matches!(s.run(0,"Paste").as_slice(), [Effect::Paste(c)] if c.text.as_ref() == Some(&path)));
        if delay == 60 {
            expected[1].1 = "1m ago".into();
            expected.insert(2, ("Last used".into(), "Just now".into()));
        }
        assert_eq!(s.view.detail(&key).unwrap().metadata, expected);
        s.run(0, "Delete");
        assert!(s.view.private_metadata(&key).is_empty());
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn non_paths_remain_bounded_text() {
    let cases = gens::tuple((
        gens::constant_from(["/", "~/"]),
        gens::constant_from([" ", "\n", "\r", "\0", "oversize"]),
        gens::constant_from([false, true]),
    ));
    property(cases, |_, (root, marker, prefix)| {
        let mut s = Session::open(crate::test_support::test_dir(), Settings::default(), 100);
        let path = format!("{root}folder/file");
        let text = match marker {
            "oversize" => format!("{path}{}界", "x".repeat(8190 - path.len())),
            " " => format!(" {path}"),
            _ if prefix => format!("{marker}{path}"),
            _ => format!("{path}{marker}"),
        };
        s.capture(Clip::text(&text));
        let row = s.items()[0];
        assert_eq!(row.sensitive.as_deref(), Some("Plain text"));
        assert!(row.title.chars().count() <= 80);
        assert!(s.view.private_metadata(&row.key).is_empty());
        let key = row.key.clone();
        s.view.selected(Some(&key));
        s.flush();
        let preview = s.view.detail(&key).unwrap().markdown;
        if marker == "oversize" {
            assert_eq!(preview, format!("{}…", &text[..8190]));
        } else {
            assert_eq!(preview, text);
        }
        assert!(matches!(s.run(0,"Paste").as_slice(), [Effect::Paste(c)] if c.text.as_ref() == Some(&text)));
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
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
                Clip::text(" \n  Héllo  \nSecond"),
                "Héllo",
                "sECOND",
                "Plain text",
                "text",
            ),
            1 => (
                Clip {
                    html: Some("<b>Bold</b>".into()),
                    ..Clip::text("Bold")
                },
                "Bold",
                "OLD",
                "Plain text",
                "text",
            ),
            2 => (
                Clip {
                    files: vec!["/a/one".into(), "/b/Two".into()],
                    url: Some("https://other.test".into()),
                    ..Clip::text("unrelated".repeat(50))
                },
                "one, Two",
                "tWo",
                "Files",
                "files",
            ),
            3 => (
                Clip {
                    url: Some("https://a.test".into()),
                    ..Clip::text("unrelated".repeat(50))
                },
                "https://a.test",
                "TEST",
                "URL",
                "url",
            ),
            _ => (image(width, 42, false), "Image", "ImAg", "Image", "image"),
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
        s.view.selected(Some(&key));
        assert!(
            s.workers.pending.lock().unwrap().is_empty(),
            "secondary text must not load"
        );
        for (index, action) in actions.into_iter().enumerate() {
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
            assert_eq!(row.accessories.len(), usize::from(private));
            assert_eq!(
                row.masked_row.as_ref().unwrap().source.as_deref(),
                Some("writer")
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
                match kind {
                    2 => "/a/one\n/b/Two",
                    3 => "https://a.test",
                    _ => c.text.as_deref().unwrap_or_default(),
                }
            );
            assert!(d.metadata.contains(&("Source".into(), "writer".into())));
            assert!(
                d.metadata
                    .contains(&("Copied".into(), format!("{}m ago", index + 1)))
            );
            assert_eq!(
                d.metadata.contains(&("Last used".into(), "1m ago".into())),
                index > 0
            );
            let p = payload(row, action);
            let mut effects = s.start(p);
            if kind != 0 && !private {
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
        let text = format!("Header\n{}\nEnd", ch.repeat(len));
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
            let initial = s.view.detail(&key).unwrap();
            assert!(
                initial
                    .metadata
                    .contains(&("Characters".into(), (len + 11).to_string()))
            );
            assert!(initial.metadata.contains(&("Lines".into(), "3".into())));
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
            assert_eq!(detail.metadata, initial.metadata);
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
                assert_eq!(e.text_len, text.len());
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
                .contains(&("Characters".into(), "700".into()))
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
            .contains(&("Characters".into(), "600".into()))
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
            (Clip::text("界\n".repeat(3000)), "界\n".repeat(3000), true),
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
                        detail.metadata.contains(&(
                            "Characters".into(),
                            entry.full_text.chars().count().to_string()
                        )),
                        "character count must always match full text"
                    );
                    assert_eq!(
                        detail
                            .metadata
                            .iter()
                            .find(|(name, _)| name == "Lines")
                            .map(|(_, value)| value.as_str()),
                        (idx == 3).then_some("3000"),
                        "line count must always match full multiline text"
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
