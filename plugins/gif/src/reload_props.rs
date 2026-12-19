use super::*;
use std::fs;
use tear_pbt::prelude::*;

type Job = Box<dyn FnOnce() + Send>;
struct Worker {
    dir: PathBuf,
    emitted: Mutex<Vec<Effect>>,
    jobs: Mutex<VecDeque<Job>>,
}
impl Services for Worker {
    fn spawn(&self, j: Job) {
        self.jobs.lock().unwrap().push_back(j);
    }
    fn spawn_after(&self, _: Duration, j: Job) {
        self.jobs.lock().unwrap().push_back(j);
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        self.dir.join("cache")
    }
    fn emit(&self, _: PluginId, e: Vec<Effect>) {
        self.emitted.lock().unwrap().extend(e)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Worker {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            dir: crate::props::trial_dir(),
            jobs: Mutex::default(),
            emitted: Mutex::default(),
        })
    }
    fn drain(&self) {
        loop {
            let Some(job) = self.jobs.lock().unwrap().pop_front() else {
                break;
            };
            job();
        }
    }
    fn size(&self) -> u64 {
        fs::read_dir(self.cache_dir())
            .unwrap()
            .map(|f| f.unwrap().metadata().unwrap().len())
            .sum()
    }
}
#[derive(Default)]
struct Source {
    generation: usize,
    search: Mutex<Option<Job>>,
    download: Mutex<Option<Job>>,
}
fn item(slug: String) -> GifItem {
    GifItem {
        title: slug.clone(),
        gif: format!("gif/{slug}"),
        preview: "thumb".into(),
        slug,
    }
}
impl Provider for Source {
    fn search(&self, q: &str, page: u32, _: &str) -> Result<Page, String> {
        let hook = self.search.lock().unwrap().take();
        if let Some(f) = hook {
            f()
        }
        Ok(Page {
            items: vec![item(format!("{}-{q}-{page}", self.generation))],
            has_next: page == 1,
        })
    }
    fn trending(&self, p: u32, id: &str) -> Result<Page, String> {
        self.search("trend", p, id)
    }
    fn fetch(&self, url: &str, _: usize) -> Result<Vec<u8>, String> {
        if url == "thumb" {
            return Ok(vec![0]);
        }
        let hook = self.download.lock().unwrap().take();
        if let Some(f) = hook {
            f()
        }
        Ok(vec![1; MIB / 2 + 1])
    }
}
fn build(w: &Worker, n: usize) -> (Arc<Gif>, Arc<Source>) {
    let source = Arc::new(Source {
        generation: n,
        ..Default::default()
    });
    let settings = Settings {
        api_key: Some(format!("key{n}")),
        locale: Some(["fr", "en"][n % 2].into()),
        content_filter: [ContentFilter::High, ContentFilter::Low][n % 2],
        cache_max_mb: if n == 0 { 2 } else { 1 },
    };
    (
        Arc::new(Gif::with_provider(settings, source.clone(), w.cache_dir())),
        source,
    )
}
fn first(v: &dyn View) -> &Item {
    let Screen::Grid { sections, .. } = v.screen() else {
        panic!("grid")
    };
    &sections[0].items[0]
}
#[tear_pbt::test]
fn interrupted_requests() {
    let report = property(
        gens::vec(
            gens::constant_from(["search", "paging", "paste", "unpolled"]),
            1..=5,
        ),
        |cx, steps| {
            let w = Worker::new();
            let (gif, mut source) = build(&w, 0);
            let r = Arc::new(Registry::new(vec![gif], w.clone()).unwrap());
            r.start();
            w.drain();
            for (i, op) in steps.into_iter().enumerate() {
                cx.collect(op);
                let host = r.host(PluginId("gif"));
                let cmd = CommandRef {
                    plugin: PluginId("gif"),
                    command: CommandId("search"),
                };
                let mut view = r.open(&cmd).outcome.unwrap();
                let (next, provider) = build(&w, i + 1);
                let registry = r.clone();
                let replacement = next;
                let swap: Job = Box::new(move || registry.replace(replacement).unwrap());
                view.set_query("cat");
                w.drain();
                assert!(view.poll());
                assert_eq!(
                    first(&*view).title,
                    format!("{i}-cat-1"),
                    "current provider"
                );
                match op {
                    "paging" => {
                        *source.search.lock().unwrap() = Some(swap);
                        let key = first(&*view).key.clone();
                        view.selected(Some(&key));
                    }
                    "paste" => {
                        *source.download.lock().unwrap() = Some(swap);
                        let Run::Plugin(p) = first(&*view).actions.primary().run.clone() else {
                            panic!("paste")
                        };
                        view.perform(p, &host);
                    }
                    "search" => {
                        *source.search.lock().unwrap() = Some(swap);
                        view.set_query("dog");
                    }
                    _ => {
                        view.set_query("dog");
                        w.drain();
                        swap();
                    }
                }
                w.drain();
                assert!(!view.poll(), "retired reply not applied");
                assert!(w.emitted.lock().unwrap().is_empty(), "no retired effects");
                assert!(!w.cache_dir().exists(), "no retired paste writes");

                source = provider;
                let mut fresh = r.open(&cmd).outcome.unwrap();
                fresh.set_query("cat");
                w.drain();
                assert!(fresh.poll());
                w.drain();
                assert_eq!(
                    first(&*fresh).title,
                    format!("{}-cat-1", i + 1),
                    "fresh provider"
                );
            }
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} {:?}", report.runs, report.statistics);
}
fn shrink(hit: bool, access: bool) {
    let w = Worker::new();
    let (old, _) = build(&w, 0);
    let r = Registry::new(vec![old.clone()], w.clone()).unwrap();
    r.start();
    w.drain();
    let mut downloads = Vec::new();
    for name in ["a", "b", "d"]
        .into_iter()
        .take(if !access && hit { 3 } else { 2 })
    {
        let clip = old.0.download(&item(name.into())).unwrap();
        downloads.push((name, clip.files[0].clone()));
    }
    assert!(w.size() > MIB as u64);
    let (next, _) = build(&w, 1);
    let before = w.size();
    r.replace(next.clone()).unwrap();
    assert_eq!(w.size(), before, "replace must defer eviction");
    assert_eq!(w.jobs.lock().unwrap().len(), 1, "startup worker");
    w.drain();
    assert!(w.size() <= MIB as u64, "startup eviction");
    if access {
        let name = if hit {
            downloads
                .iter()
                .find(|(_, path)| path.exists())
                .expect("one cached file")
                .0
        } else {
            "c"
        };
        next.0.download(&item(name.into())).unwrap();
    }
    assert!(w.size() <= MIB as u64, "reduced budget");
}
#[tear_pbt::test]
fn budget_after_access() {
    let report = property(gens::bool(), |cx, hit| {
        cx.collect(if hit { "hit" } else { "miss" });
        shrink(hit, true)
    })
    .runs(16)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} {:?}", report.runs, report.statistics);
}
#[tear_pbt::test]
fn budget_on_replace() {
    property(gens::bool(), |cx, hit| {
        cx.collect(if hit { "three files" } else { "two files" });
        shrink(hit, false)
    })
    .runs(16)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn replacement_during_fetch_prevents_late_cache_write() {
    let w = Worker::new();
    let (old, source) = build(&w, 0);
    let registry = Registry::new(vec![old.clone()], w.clone()).unwrap();
    registry.start();
    w.drain();
    old.0.download(&item("a".into())).unwrap();
    old.0.download(&item("b".into())).unwrap();
    let (entered, ready) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    *source.download.lock().unwrap() = Some(Box::new(move || {
        entered.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
    }));
    let downloader = old.clone();
    let pending = std::thread::spawn(move || downloader.0.download(&item("late".into())));
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let (next, _) = build(&w, 1);
    registry.replace(next.clone()).unwrap();
    w.drain();
    assert!(Arc::ptr_eq(
        old.0.disk.get().unwrap(),
        next.0.disk.get().unwrap()
    ));
    assert!(w.size() <= MIB as u64);
    release.send(()).unwrap();
    assert_eq!(
        pending.join().unwrap().unwrap_err().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert!(w.size() <= MIB as u64);
}

#[test]
fn replacement_waits_for_download_disk_section() {
    let w = Worker::new();
    let (old, _) = build(&w, 0);
    let registry = Registry::new(vec![old.clone()], w.clone()).unwrap();
    registry.start();
    w.drain();
    old.0.download(&item("a".into())).unwrap();
    let (entered, ready) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let downloader = old.clone();
    let writer = std::thread::spawn(move || {
        downloader
            .0
            .download_with(
                &item("b".into()),
                |path| fs::File::open(path),
                |_, _| {
                    entered.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(10)).unwrap();
                    Ok(())
                },
            )
            .unwrap();
    });
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let (next, _) = build(&w, 1);
    let (done, finished) = std::sync::mpsc::channel();
    let replacement = std::thread::spawn(move || {
        registry.replace(next).unwrap();
        done.send(()).unwrap();
        registry
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !old.0.stopped() {
        assert!(
            std::time::Instant::now() < deadline,
            "replacement did not reach stop"
        );
        std::thread::yield_now();
    }
    assert_eq!(
        finished.recv_timeout(Duration::from_millis(50)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    );
    release.send(()).unwrap();
    writer.join().unwrap();
    let _registry = replacement.join().unwrap();
    assert!(w.size() > MIB as u64);
    w.drain();
    assert!(w.size() <= MIB as u64);
}
