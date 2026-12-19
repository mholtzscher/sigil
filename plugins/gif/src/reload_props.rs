use super::*;
use std::fs;
use tear_pbt::prelude::*;

type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Worker(PathBuf, Mutex<Vec<Effect>>);
impl Services for Worker {
    fn spawn(&self, j: Job) {
        j()
    }
    fn spawn_after(&self, _: Duration, j: Job) {
        j()
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.0.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        self.0.join("cache")
    }
    fn emit(&self, _: PluginId, e: Vec<Effect>) {
        self.1.lock().unwrap().extend(e)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Worker {
    fn new() -> Arc<Self> {
        Arc::new(Self(
            std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
            Mutex::default(),
        ))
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
            for (i, op) in steps.into_iter().enumerate() {
                cx.collect(op);
                let host = r.host(PluginId("gif"));
                let cmd = CommandRef {
                    plugin: PluginId("gif"),
                    command: CommandId("search"),
                };
                let mut view = r.open(&cmd).unwrap();
                let (next, provider) = build(&w, i + 1);
                let registry = r.clone();
                let replacement = next;
                let swap: Job = Box::new(move || registry.replace(replacement).unwrap());
                view.set_query("cat");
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
                        swap();
                    }
                }
                assert!(!view.poll(), "retired reply not applied");
                assert!(w.1.lock().unwrap().is_empty(), "no retired effects");
                assert!(!w.cache_dir().exists(), "no retired paste writes");

                source = provider;
                let mut fresh = r.open(&cmd).unwrap();
                fresh.set_query("cat");
                assert!(fresh.poll());
                assert_eq!(
                    first(&*fresh).title,
                    format!("{}-cat-1", i + 1),
                    "fresh provider"
                );
            }
        },
    )
    .check();
    eprintln!("{} {:?}", report.runs, report.statistics);
}
fn shrink(hit: bool, access: bool) {
    let w = Worker::new();
    let (old, _) = build(&w, 0);
    let r = Registry::new(vec![old.clone()], w.clone()).unwrap();
    r.start();
    for name in ["a", "b", "d"]
        .into_iter()
        .take(if !access && hit { 3 } else { 2 })
    {
        old.0.download(&item(name.into())).unwrap();
    }
    assert!(w.size() > MIB as u64);
    let (next, _) = build(&w, 1);
    r.replace(next.clone()).unwrap();
    if access {
        next.0
            .download(&item(if hit { "b" } else { "c" }.into()))
            .unwrap();
    }
    assert!(w.size() <= MIB as u64, "reduced budget");
}
#[tear_pbt::test]
fn budget_after_access() {
    let report = property(gens::bool(), |cx, hit| {
        cx.collect(if hit { "hit" } else { "miss" });
        shrink(hit, true)
    })
    .check();
    eprintln!("{} {:?}", report.runs, report.statistics);
}
#[tear_pbt::test]
fn budget_on_replace() {
    property(gens::bool(), |cx, hit| {
        cx.collect(if hit { "three files" } else { "two files" });
        shrink(hit, false)
    })
    .check();
}
