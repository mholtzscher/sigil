use super::*;
use std::{fs, sync::mpsc};
use tear_pbt::prelude::*;

pub(crate) fn trial_dir() -> PathBuf {
    let name = format!("sigil-gif-{}", uuid::Uuid::new_v4());
    let ram = PathBuf::from("/dev/shm").join(&name);
    if fs::create_dir(&ram).is_ok() {
        ram
    } else {
        std::env::temp_dir().join(name)
    }
}
type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Worker {
    ready: Mutex<VecDeque<Job>>,
    timers: Mutex<Vec<Job>>,
    emitted: Mutex<Vec<Effect>>,
    dir: PathBuf,
}
impl Services for Worker {
    fn spawn(&self, job: Job) {
        self.ready.lock().unwrap().push_back(job);
    }
    fn spawn_after(&self, d: Duration, job: Job) {
        assert_eq!(d, Duration::from_millis(300));
        self.timers.lock().unwrap().push(job);
    }
    fn emit(&self, _: PluginId, e: Vec<Effect>) {
        self.emitted.lock().unwrap().extend(e)
    }
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        self.dir.join("cache")
    }
    fn wake(&self) {}
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Worker {
    fn fire(&self, reverse: bool) {
        let mut jobs = std::mem::take(&mut *self.timers.lock().unwrap());
        if reverse {
            jobs.reverse()
        }
        for job in jobs {
            job()
        }
    }
    fn drain(&self) {
        loop {
            let Some(job) = self.ready.lock().unwrap().pop_front() else {
                break;
            };
            job()
        }
    }
}
fn item(name: &str) -> GifItem {
    GifItem {
        slug: name.into(),
        title: name.into(),
        preview: format!("t/{name}"),
        gif: format!("g/{name}"),
    }
}
type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);
#[derive(Default)]
struct Source {
    calls: Mutex<Vec<(String, u32)>>,
    urls: Mutex<Vec<String>>,
    pages: Mutex<VecDeque<Result<Page, String>>>,
    gate: Mutex<Option<Gate>>,
}
impl Provider for Source {
    fn search(&self, q: &str, page: u32, _: &str) -> Result<Page, String> {
        self.calls.lock().unwrap().push((q.into(), page));
        let gate = self.gate.lock().unwrap().take();
        if let Some((signal, wait)) = gate {
            signal.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        self.pages.lock().unwrap().pop_front().unwrap_or_else(|| {
            Ok(Page {
                items: vec![item(q)],
                has_next: false,
            })
        })
    }
    fn trending(&self, page: u32, id: &str) -> Result<Page, String> {
        self.search("trend", page, id)
    }
    fn fetch(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        assert_eq!(limit, 25 * MIB);
        self.urls.lock().unwrap().push(url.into());
        match url {
            s if s[2..].starts_with("big") => {
                Ok(vec![
                    s.as_bytes()[0];
                    s[5..].split('-').next().unwrap().parse().unwrap()
                ])
            }
            "g/bad" => Err("failure".into()),
            "g/huge" => Ok(vec![0; MIB + 1]),
            s if s.starts_with("g/disk") => Ok(vec![1; 400 * 1024]),
            _ => Ok(url.as_bytes().to_vec()),
        }
    }
}
struct Fixture {
    _registry: Registry,
    w: Arc<Worker>,
    src: Arc<Source>,
    gif: Arc<Gif>,
    host: Host,
    v: Box<dyn View>,
}
impl Fixture {
    fn new(enabled: bool) -> Self {
        let w = Arc::new(Worker {
            dir: trial_dir(),
            ready: Mutex::default(),
            timers: Mutex::default(),
            emitted: Mutex::default(),
        });
        let src = Arc::new(Source::default());
        let gif = Arc::new(Gif::with_provider(
            Settings {
                api_key: enabled.then(|| "key".into()),
                cache_max_mb: 1,
                ..Settings::default()
            },
            src.clone(),
            w.cache_dir(),
        ));
        let registry = Registry::new(vec![gif.clone()], w.clone()).unwrap();
        let host = registry.host(PluginId("gif"));
        let v = gif.open(&CommandId("search"), host.clone()).unwrap();
        Self {
            _registry: registry,
            w,
            src,
            gif,
            host,
            v,
        }
    }
    fn reopen(&mut self) {
        self.v = self
            .gif
            .open(&CommandId("search"), self.host.clone())
            .unwrap();
    }
    fn rows(&self) -> Vec<&Item> {
        let Screen::Grid {
            sections,
            columns: 4,
        } = self.v.screen()
        else {
            panic!("grid")
        };
        let rows: Vec<_> = sections.iter().flat_map(|s| &s.items).collect();
        assert_eq!(
            rows.iter().map(|i| &i.key).collect::<HashSet<_>>().len(),
            rows.len(),
            "unique keys"
        );
        rows
    }
    fn act(&mut self, index: usize, n: usize) -> Outcome {
        let Run::Plugin(p) = &self.rows()[index].actions.iter().nth(n).unwrap().run else {
            panic!("action")
        };
        self.v.perform(p.clone(), &self.host)
    }
    fn page(&self, names: &[String], next: bool) {
        self.src.pages.lock().unwrap().push_back(Ok(Page {
            items: names.iter().map(|s| item(s)).collect(),
            has_next: next,
        }));
    }
    fn settle(&mut self) {
        self.w.fire(false);
        self.w.drain();
        self.v.poll();
        assert!(self.w.ready.lock().unwrap().len() <= 6, "worker cap");
        self.w.drain();
        self.v.poll();
    }
}

#[tear_pbt::test]
fn query_races() {
    property(
        (
            gens::bool(),
            gens::vec(gens::usize_range(0..=7), 0..=22),
            gens::bool(),
        ),
        |cx, (enabled, steps, reverse)| {
            let mut f = Fixture::new(enabled);
            let mut q = String::new();
            let mut seen = HashSet::new();
            if enabled {
                // Let the first provider call finish after a generated sequence of edits.
                let (signal, started) = mpsc::channel();
                let (resume, wait) = mpsc::channel();
                *f.src.gate.lock().unwrap() = Some((signal, wait));
                f.v.set_query("old");
                let job = f.w.timers.lock().unwrap().pop().unwrap();
                let pending = std::thread::spawn(job);
                started.recv_timeout(Duration::from_secs(5)).unwrap();
                f.v.set_query("");
                let mut settled = HashSet::from(["old".to_owned()]);
                for op in steps {
                    if matches!(op, 5 | 7) {
                        settled.insert(if q.is_empty() {
                            "trend".to_owned()
                        } else {
                            q.clone()
                        });
                    }
                    match op {
                        0..=2 => q.push(if op == 0 { 'b' } else { 'a' }),
                        3 => {
                            q.pop();
                        }
                        4 => {
                            q.clear();
                            f.reopen()
                        }
                        5 => {
                            f.w.fire(reverse);
                            f.w.drain();
                        }
                        6 => {
                            f.v.poll();
                        }
                        _ => f.settle(),
                    }
                    f.v.set_query(&format!(" {q} "));
                    for row in f.rows() {
                        assert_eq!(
                            row.title,
                            if q.is_empty() { "trend" } else { &q },
                            "current query"
                        )
                    }
                }
                f.w.fire(reverse);
                f.w.drain();
                resume.send(()).unwrap();
                pending.join().unwrap();
                f.settle();
                settled.insert(if q.is_empty() {
                    "trend".to_owned()
                } else {
                    q.clone()
                });
                for (name, page) in f.src.calls.lock().unwrap().iter() {
                    assert_eq!(*page, 1);
                    assert!(seen.insert(name.clone()), "one request per cached query");
                }
                assert_eq!(seen, settled, "debounce");
                cx.collect(if reverse {
                    "newest first"
                } else {
                    "oldest first"
                });
                assert_eq!(f.rows().len(), 1);
                assert_eq!(f.rows()[0].title, if q.is_empty() { "trend" } else { &q });
            } else {
                cx.collect("disabled");
                for op in steps {
                    if op == 4 {
                        f.reopen()
                    } else {
                        f.v.set_query(&op.to_string())
                    }
                }
                f.settle();
                assert!(
                    f.src.calls.lock().unwrap().is_empty() && f.src.urls.lock().unwrap().is_empty()
                );
                assert_eq!(f.rows()[0].title, "Add a Klipy API key");
            }
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn pagination() {
    property(
        (
            gens::usize_range(0..=5),
            gens::bool(),
            gens::bool(),
            gens::bool(),
        ),
        |cx, (skip, fail, duplicate, next)| {
            let mut f = Fixture::new(true);
            f.page(&["a".into(), "a".into()], true);
            f.settle();
            assert_eq!(f.rows().len(), 1);
            for _ in 0..skip {
                let names = if duplicate { vec!["a".into()] } else { vec![] };
                f.page(&names, true);
            }
            if fail {
                f.src.pages.lock().unwrap().push_back(Err("429".into()))
            }
            f.page(&["a".into(), "b".into(), "b".into()], next);
            let key = f.rows()[0].key.clone();
            f.v.selected(Some(&key));
            f.v.selected(Some(&key));
            f.settle();
            assert_eq!(
                f.src.calls.lock().unwrap().len(),
                1 + (skip + 1).min(4),
                "bounded skip"
            );
            for tag in [("stalled", skip >= 4), ("failure", fail)] {
                if tag.1 {
                    cx.collect(tag.0);
                    assert_eq!(
                        f.rows()
                            .iter()
                            .map(|i| i.title.as_str())
                            .collect::<Vec<_>>(),
                        ["a", "Load More"]
                    );
                    if tag.0 == "failure" {
                        assert!(
                            matches!(&f.w.emitted.lock().unwrap()[..],[Effect::Hud(e)] if e=="429")
                        )
                    }
                    f.act(1, 0);
                    f.settle();
                }
            }
            assert_eq!(
                f.rows()
                    .iter()
                    .map(|i| i.title.as_str())
                    .collect::<Vec<_>>(),
                ["a", "b"]
            );
            let mut pages = (1..=skip as u32 + 2).collect::<Vec<_>>();
            if fail {
                pages.push(skip as u32 + 2)
            }
            assert_eq!(
                f.src
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|c| c.1)
                    .collect::<Vec<_>>(),
                pages
            );
            let key = f.rows()[1].key.clone();
            f.v.selected(Some(&key));
            f.settle();
            assert_eq!(
                f.src.calls.lock().unwrap().len(),
                pages.len() + usize::from(next)
            );
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
#[tear_pbt::test]
fn selection_windows() {
    property(gens::vec(gens::usize_range(0..=120), 1..=12), check_moves)
        .runs(32)
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
}

fn check_moves(cx: &mut tear_pbt::PropCx<'_>, moves: Vec<usize>) {
    let mut f = Fixture::new(true);
    // Grow the real grid through five full pages, leaving the workers queued.
    for page in 0..5 {
        f.page(
            &(0..24)
                .map(|i| (24 * page + i).to_string())
                .collect::<Vec<_>>(),
            page < 4,
        );
        if page == 0 {
            f.w.drain()
        } else {
            let key = f.rows().last().unwrap().key.clone();
            f.v.selected(Some(&key));
            let load = f.w.ready.lock().unwrap().pop_back().unwrap();
            load();
        }
        assert!(f.v.poll());
        assert_eq!(f.w.ready.lock().unwrap().len(), 6, "six preview workers");
    }
    let mut old = None;
    for (step, m) in moves.iter().enumerate() {
        let center = m % 120;
        let key = f.rows()[center].key.clone();
        f.v.selected(Some(&key));
        if step % 2 == 0 && step + 1 < moves.len() {
            continue;
        }
        cx.collect(if center < 48 {
            "left"
        } else if center >= 72 {
            "right"
        } else {
            "middle"
        });
        assert!(f.w.ready.lock().unwrap().len() <= 6);
        f.w.drain();
        f.v.poll();
        let urls = std::mem::take(&mut *f.src.urls.lock().unwrap());
        for url in &urls {
            if let Some(n) = url.strip_prefix("t/") {
                assert!(
                    center.abs_diff(n.parse().unwrap()) <= 48,
                    "thumbnail radius"
                );
            } else {
                assert_eq!(url, &format!("g/{center}"), "no stale detail");
            }
        }
        assert!(urls.iter().filter(|u| u.starts_with("g/")).count() <= 1);
        if let Some((index, weak)) = old.take()
            && index != center
        {
            let weak: std::sync::Weak<[u8]> = weak;
            assert!(weak.upgrade().is_none(), "released old detail");
        }
        let Some(ImageSrc::Bytes { data, .. }) = f.v.detail(&key).unwrap().image else {
            panic!("detail")
        };
        assert_eq!(&*data, format!("g/{center}").as_bytes());
        old = Some((center, Arc::downgrade(&data)));
        for (i, row) in f.rows().iter().enumerate() {
            if center.abs_diff(i) <= 48 {
                assert!(
                    matches!(&row.icon,Icon::Image(ImageSrc::Bytes{data,..}) if &**data==format!("t/{i}").as_bytes())
                );
            }
        }
    }
}

#[tear_pbt::test]
fn clipboard_history() {
    property(
        gens::vec(
            gens::tuple((gens::usize_range(0..=5), gens::usize_range(0..=2))),
            1..=12,
        ),
        check_steps,
    )
    .runs(24)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn check_steps(cx: &mut tear_pbt::PropCx<'_>, steps: Vec<(usize, usize)>) {
    let mut f = Fixture::new(true);
    let names = ["disk0", "disk1", "disk2", "disk3", "bad", "huge"].map(str::to_owned);
    f.page(&names, false);
    f.v.set_query("items");
    f.settle();
    // Start at the eviction boundary and compare consecutive snapshots.
    let initial: Vec<_> = (0..50).map(|i| item(&format!("old{i}"))).collect();
    fs::write(
        f.host.data_dir().join("recent.json"),
        serde_json::to_vec(&initial).unwrap(),
    )
    .unwrap();
    let mut snapshot: Vec<_> = initial.into_iter().map(|i| i.slug).collect();
    for (index, op) in steps {
        let name = &names[index];
        let result = f.act(index, op);
        f.w.drain();
        let effects = std::mem::take(&mut *f.w.emitted.lock().unwrap());
        if op == 2 {
            cx.collect("URL");
            assert!(
                matches!(result,Outcome::Done(e) if matches!(&e[..],[Effect::Copy(c)] if c.text==Some(format!("g/{name}"))))
            );
            assert!(effects.is_empty());
        } else if index >= 4 {
            cx.collect("rejected");
            assert!(matches!(&effects[..],[Effect::Hud(e)] if e=="Couldn't download GIF"));
        } else {
            cx.collect(if op == 0 { "paste" } else { "copy" });
            let clip = match &effects[..] {
                [Effect::Copy(c)] if op == 1 => c,
                [Effect::Paste(c)] if op == 0 => c,
                _ => panic!("clipboard effect"),
            };
            assert_eq!(clip.url, Some(format!("g/{name}")));
            let bytes = fs::read(&clip.files[0]).unwrap();
            assert_eq!(bytes.len(), 400 * 1024);
            for mime in ["image/gif", "com.compuserve.gif"] {
                assert!(clip.custom.iter().any(|(k, b)| k == mime && **b == bytes));
            }
            let size: u64 = fs::read_dir(f.w.cache_dir())
                .unwrap()
                .map(|e| e.unwrap().metadata().unwrap().len())
                .sum();
            assert!(size <= MIB as u64, "disk budget");
        }
        let after: Vec<_> = f
            .gif
            .0
            .recent(&f.host)
            .into_iter()
            .map(|i| i.slug)
            .collect();
        assert!(after.len() <= 50);
        assert_eq!(
            after.iter().collect::<HashSet<_>>().len(),
            after.len(),
            "unique slugs"
        );
        if op != 2 && index >= 4 {
            assert_eq!(after, snapshot, "rejected download changed Recent");
        } else {
            assert_eq!(after.first(), Some(name), "successful use goes first");
            assert_eq!(after.len(), snapshot.len(), "full Recent stays full");
            let others = snapshot.iter().filter(|slug| *slug != name);
            assert!(
                after[1..].iter().eq(others.take(after.len() - 1)),
                "other GIFs retain their order"
            );
        }
        snapshot = after;
    }
    f.reopen();
    f.settle();
    let Screen::Grid { sections, .. } = f.v.screen() else {
        panic!("grid")
    };
    assert_eq!(sections[0].title.as_deref(), Some("Recent"));
    assert_eq!(
        sections[0]
            .items
            .iter()
            .map(|row| row.title.as_str())
            .collect::<Vec<_>>(),
        snapshot,
        "reopened Recent order"
    );
}

#[test]
fn recent_after_skipped_failure() {
    for n in 1..=3 {
        let mut f = Fixture::new(true);
        f.gif.0.record(&f.host, item("saved"));
        for _ in 0..n {
            f.page(&[], true)
        }
        f.src.pages.lock().unwrap().push_back(Err("429".into()));
        f.settle();
        assert_eq!(
            f.rows()
                .iter()
                .map(|i| i.title.as_str())
                .collect::<Vec<_>>(),
            ["saved", "Load More"],
            "keep Recent after {n} empty pages"
        );
    }
}

#[tear_pbt::test]
fn preview_bytes() {
    property(
        gens::constant_from([22 * MIB, 22 * MIB + 1, 25 * MIB, 25 * MIB + 1]),
        check_size,
    )
    .runs(8)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn check_size(cx: &mut tear_pbt::PropCx<'_>, size: usize) {
    let mut f = Fixture::new(true);
    // Two 21 MiB thumbs leave exactly 22 MiB free. A detail uses its own slot.
    f.page(
        &[
            format!("big{}-a", 21 * MIB),
            format!("big{}-b", 21 * MIB),
            format!("big{size}-c"),
        ],
        false,
    );
    f.settle();
    let key = f.rows()[2].key.clone();
    f.v.selected(Some(&key));
    f.settle();
    let rows = f.rows();
    let sizes: Vec<_> = rows
        .iter()
        .map(|row| match &row.icon {
            Icon::Image(ImageSrc::Bytes { data, .. }) => data.len(),
            Icon::None => 0,
            _ => panic!("thumbnail"),
        })
        .collect();
    assert!(sizes.iter().sum::<usize>() <= 64 * MIB, "thumbnail bytes");
    if size > 25 * MIB {
        cx.collect("oversized");
        assert_eq!(sizes, [21 * MIB, 21 * MIB, 0]);
        assert!(f.v.detail(&key).unwrap().image.is_none());
    } else {
        cx.collect(if size == 22 * MIB {
            "exact"
        } else {
            "eviction"
        });
        assert_eq!(sizes[2], size);
        assert_eq!(
            sizes[0] + sizes[1],
            if size == 22 * MIB { 42 * MIB } else { 21 * MIB }
        );
        assert!(
            matches!(f.v.detail(&key).unwrap().image,Some(ImageSrc::Bytes{data,..}) if data.len()==size && data[0]==b'g')
        );
    }
}
