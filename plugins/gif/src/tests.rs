use super::*;
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
};

type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Fake {
    pages: Mutex<VecDeque<Result<Page, String>>>,
    urls: Mutex<Vec<String>>,
    calls: Mutex<Vec<(String, u32, String)>>,
    downloads: AtomicUsize,
    old_search: Option<(
        std::sync::mpsc::Sender<()>,
        Mutex<std::sync::mpsc::Receiver<()>>,
    )>,
    preview_barrier: Option<std::sync::Barrier>,
    active: AtomicUsize,
    peak: AtomicUsize,
}
fn item(name: &str) -> GifItem {
    GifItem {
        slug: name.into(),
        title: name.into(),
        preview: format!("tiny/{name}"),
        gif: format!("full/{name}"),
    }
}
impl Provider for Fake {
    fn search(&self, q: &str, page: u32, id: &str) -> Result<Page, String> {
        self.calls.lock().unwrap().push((q.into(), page, id.into()));
        if let Some(page) = self.pages.lock().unwrap().pop_front() {
            return page;
        }
        if q == "old"
            && let Some((started, resume)) = &self.old_search
        {
            started.send(()).unwrap();
            resume
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        if q == "error" {
            return Err("Klipy request failed (429)".into());
        }
        Ok(Page {
            items: if self.preview_barrier.is_some() {
                (0..24).map(|i| item(&i.to_string())).collect()
            } else if page == 1 {
                vec![
                    item(q),
                    item("dog"),
                    item("bad"),
                    item("oversize"),
                    item("last"),
                ]
            } else {
                vec![item("dog"), item("new")]
            },
            has_next: page == 1,
        })
    }
    fn trending(&self, page: u32, id: &str) -> Result<Page, String> {
        self.search("trend", page, id)
    }
    fn fetch(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        self.urls.lock().unwrap().push(url.into());
        assert_eq!(limit, LIMIT);
        let n = self.downloads.fetch_add(1, Ordering::Relaxed);
        if let Some(barrier) = &self.preview_barrier {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(active, Ordering::SeqCst);
            if n < 6 {
                barrier.wait();
            }
            self.active.fetch_sub(1, Ordering::SeqCst);
        }
        match url {
            "full/bad" => Err("failed".into()),
            "full/oversize" => Ok(vec![0; 25 * MIB + 1]),
            s if s.starts_with("full/disk-") => Ok(vec![0; 400 * 1024]),
            _ => Ok(url.as_bytes().to_vec()),
        }
    }
}
struct Queue {
    deferred: Mutex<VecDeque<(Duration, Job)>>,
    dir: PathBuf,
    jobs: Mutex<VecDeque<Job>>,
    effects: Mutex<Vec<Effect>>,
    wakes: AtomicUsize,
}
impl Services for Queue {
    fn spawn(&self, job: Job) {
        self.jobs.lock().unwrap().push_back(job)
    }
    fn spawn_after(&self, delay: Duration, job: Job) {
        self.deferred.lock().unwrap().push_back((delay, job));
    }
    fn wake(&self) {
        self.wakes.fetch_add(1, Ordering::Relaxed);
    }
    fn data_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        self.dir.join("cache")
    }
    fn emit(&self, _: PluginId, effects: Vec<Effect>) {
        self.effects.lock().unwrap().extend(effects);
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Queue {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            dir: std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
            deferred: Mutex::default(),
            jobs: Mutex::default(),
            effects: Mutex::default(),
            wakes: AtomicUsize::default(),
        })
    }
    fn drain(&self) {
        loop {
            let Some(job) = self.jobs.lock().unwrap().pop_front() else {
                break;
            };
            job()
        }
    }
    fn deferred_job(&self) -> Job {
        let (delay, job) = self.deferred.lock().unwrap().pop_front().unwrap();
        assert_eq!(delay, Duration::from_millis(300));
        job
    }
    fn settle(&self, v: &mut dyn View) {
        loop {
            while !self.deferred.lock().unwrap().is_empty() {
                self.deferred_job()();
            }
            self.drain();
            if !v.poll() {
                break;
            }
        }
    }
    fn setup(
        self: &Arc<Self>,
        fake: Arc<Fake>,
        enabled: bool,
    ) -> (Arc<Gif>, Host, Box<dyn View>, Registry) {
        let settings = Settings {
            api_key: enabled.then(|| "key".into()),
            cache_max_mb: 32,
            ..Settings::default()
        };
        let gif = Arc::new(Gif::with_provider(settings, fake, self.cache_dir()));
        let registry = Registry::new(vec![gif.clone()], self.clone()).unwrap();
        registry.start();
        let plugin = PluginId("gif");
        let v = registry
            .open(&CommandRef {
                plugin,
                command: CommandId("search"),
            })
            .outcome
            .unwrap();
        (gif, registry.host(plugin), v, registry)
    }
}
fn sections(view: &dyn View) -> &[Section] {
    let Screen::Grid { sections, .. } = view.screen() else {
        panic!()
    };
    sections
}
fn payload(item: &Item, n: usize) -> Payload {
    let Run::Plugin(p) = &item.actions.iter().nth(n).unwrap().run else {
        panic!()
    };
    p.clone()
}

#[test]
fn no_key() {
    let queue = Queue::new();
    let fake = Arc::new(Fake::default());
    let (_, _, mut v, _registry) = queue.setup(fake.clone(), false);
    v.set_query("cats");
    queue.settle(&mut *v);
    let [row] = sections(&*v)[0].items.as_slice() else {
        panic!()
    };
    assert!(matches!(row.icon, Icon::Symbol("key")));
    assert_eq!(row.title, "Add a Klipy API key");
    let Run::Effect(Effect::Copy(c)) = &row.actions.primary().run else {
        panic!()
    };
    assert_eq!(c.text.as_deref(), Some("[plugins.gif]\napi_key = \"…\""));
    assert!(fake.calls.lock().unwrap().is_empty());
    assert_eq!(fake.downloads.load(Ordering::Relaxed), 0);
}

#[test]
fn environment_supplies_missing_key() {
    let mut settings = Settings::default();
    settings.resolve_key(|name| {
        assert_eq!(name, "KLIPY_API_KEY");
        Some("env".into())
    });
    assert_eq!(settings.api_key.as_deref(), Some("env"));
    settings.resolve_key(|_| panic!("explicit key must win"));
}

#[test]
fn typing_debounces_to_one_search() {
    let queue = Queue::new();
    let fake = Arc::new(Fake::default());
    let (_, _, mut view, _registry) = queue.setup(fake.clone(), true);
    for query in ["c", "ca", "cats"] {
        view.set_query(query)
    }
    queue.drain();
    assert_eq!(queue.deferred.lock().unwrap().len(), 3);
    assert!(fake.calls.lock().unwrap().is_empty());
    for _ in 0..2 {
        queue.deferred_job()();
        assert!(fake.calls.lock().unwrap().is_empty());
    }
    queue.deferred_job()();
    assert_eq!(fake.calls.lock().unwrap()[0].0, "cats");
    queue.settle(&mut *view);
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    assert_eq!(sections(&*view)[0].items[0].title, "cats");
}

#[test]
fn cached_query_skips_second_search() {
    let queue = Queue::new();
    let fake = Arc::new(Fake::default());
    let (_, _, mut view, _registry) = queue.setup(fake.clone(), true);
    for query in ["cats", "", "cats"] {
        view.set_query(query);
        queue.settle(&mut *view);
    }
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    assert_eq!(sections(&*view)[0].items[0].title, "cats");
}

#[test]
fn superseded_unpolled_results_are_discarded() {
    let queue = Queue::new();
    let (_, _, mut view, _registry) = queue.setup(Arc::default(), true);
    queue.drain();
    view.set_query("cats");
    assert!(!view.poll());
    queue.settle(&mut *view);
    assert_eq!(sections(&*view)[0].title.as_deref(), Some("Results"));
}

#[test]
fn older_in_flight_search_finishing_last_is_discarded() {
    let queue = Queue::new();
    let (started, entered) = std::sync::mpsc::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let fake = Arc::new(Fake {
        old_search: Some((started, Mutex::new(resume))),
        ..Fake::default()
    });
    let (gif, _, mut view, _registry) = queue.setup(fake.clone(), true);
    view.set_query("old");
    let old = std::thread::spawn(queue.deferred_job());
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    view.set_query("new");
    queue.settle(&mut *view);
    assert_eq!(sections(&*view)[0].items[0].title, "new");
    release.send(()).unwrap();
    old.join().unwrap();
    assert!(!view.poll());
    assert_eq!(sections(&*view)[0].items[0].title, "new");
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    assert!(
        !gif.0
            .results
            .lock()
            .unwrap()
            .iter()
            .any(|(q, _)| q == "old")
    );
}

#[test]
fn provider_error_shows_one_warning() {
    let queue = Queue::new();
    let (_, _, mut view, _registry) = queue.setup(Arc::default(), true);
    view.set_query("error");
    queue.settle(&mut *view);
    let [err] = sections(&*view)[0].items.as_slice() else {
        panic!()
    };
    assert!(matches!(err.icon, Icon::Symbol("warning")));
    assert_eq!(err.title, "Klipy request failed (429)");
}

#[test]
fn root_suggestion_prefills_initial_query() {
    let queue = Queue::new();
    let (gif, host, _, _registry) = queue.setup(Arc::default(), true);
    let suggestion = gif.suggest(&Query::new("GiF cats")).remove(0);
    assert!(matches!(
        gif.manifest().commands[0].icon,
        Icon::Symbol("gif")
    ));
    assert!(matches!(suggestion.icon, Icon::Symbol("gif")));
    assert_eq!(suggestion.title, "Search GIFs for “cats”");
    let Outcome::Push(mut pushed) = gif.perform(payload(&suggestion, 0), &host) else {
        panic!()
    };
    assert_eq!(pushed.initial_query(), "cats");
    assert_eq!(pushed.placeholder(), "Search KLIPY");
    queue.settle(&mut *pushed);
    assert_eq!(sections(&*pushed)[0].items[0].title, "cats");
}

#[test]
fn preview_bytes_replace_placeholder_and_wake() {
    let queue = Queue::new();
    let (_, _, mut view, _registry) = queue.setup(Arc::default(), true);
    queue.drain();
    assert!(view.poll());
    assert!(matches!(sections(&*view)[0].items[0].icon, Icon::None));
    let wakes = queue.wakes.load(Ordering::Relaxed);
    queue.settle(&mut *view);
    assert!(queue.wakes.load(Ordering::Relaxed) > wakes);
    assert!(
        matches!(&sections(&*view)[0].items[0].icon,Icon::Image(ImageSrc::Bytes{data,..}) if &**data==b"tiny/trend")
    );
}

#[test]
fn six_preview_downloads_at_most() {
    let queue = Queue::new();
    let fake = Arc::new(Fake {
        preview_barrier: Some(std::sync::Barrier::new(6)),
        ..Fake::default()
    });
    let (_, _, mut view, _registry) = queue.setup(fake.clone(), true);
    queue.drain();
    assert!(view.poll());
    let jobs = std::mem::take(&mut *queue.jobs.lock().unwrap());
    assert_eq!(jobs.len(), 6);
    std::thread::scope(|scope| {
        for job in jobs {
            scope.spawn(job);
        }
    });
    assert_eq!(fake.peak.load(Ordering::SeqCst), 6);
    assert_eq!(fake.downloads.load(Ordering::Relaxed), 24);
    assert!(view.poll());
    assert!(
        sections(&*view)[0]
            .items
            .iter()
            .all(|i| matches!(i.icon, Icon::Image(_)))
    );
}

struct Fixture {
    _registry: Registry,
    queue: Arc<Queue>,
    fake: Arc<Fake>,
    host: Host,
    view: Box<dyn View>,
}
impl Fixture {
    fn new() -> Self {
        let queue = Queue::new();
        let fake = Arc::new(Fake::default());
        let (_, host, mut view, _registry) = queue.setup(fake.clone(), true);
        queue.settle(&mut *view);
        Self {
            _registry,
            queue,
            fake,
            host,
            view,
        }
    }
    fn row(&self, index: usize) -> &Item {
        &sections(&*self.view)[0].items[index]
    }
    fn run(&mut self, index: usize, action: usize) -> Vec<Effect> {
        let payload = payload(self.row(index), action);
        let Outcome::Done(effects) = self.view.perform(payload, &self.host) else {
            panic!()
        };
        self.queue.drain();
        if action == 2 {
            return effects;
        }
        assert!(effects.is_empty());
        std::mem::take(&mut *self.queue.effects.lock().unwrap())
    }
}

#[test]
fn detail_does_not_schedule_work() {
    let f = Fixture::new();
    let downloads = f.fake.downloads.load(Ordering::Relaxed);
    for _ in 0..3 {
        assert!(f.view.detail(&f.row(4).key).is_some());
    }
    assert!(f.queue.jobs.lock().unwrap().is_empty());
    assert_eq!(f.fake.downloads.load(Ordering::Relaxed), downloads);
    assert_eq!(f.fake.calls.lock().unwrap().len(), 1);
}

#[test]
fn selected_loads_larger_preview() {
    let mut f = Fixture::new();
    let key = f.row(0).key.clone();
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    assert!(
        matches!(f.view.detail(&key).unwrap().image,Some(ImageSrc::Bytes{data,..}) if &*data==b"full/trend")
    );
    assert_eq!(f.fake.calls.lock().unwrap().len(), 1);
}

#[test]
fn last_row_requests_next_page_once_and_deduplicates() {
    let mut f = Fixture::new();
    let key = f.row(4).key.clone();
    f.view.selected(Some(&key));
    f.view.selected(Some(&key));
    f.view.selected(None);
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    let calls = f.fake.calls.lock().unwrap();
    assert_eq!(calls.iter().map(|c| c.1).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(
        sections(&*f.view)[0]
            .items
            .iter()
            .map(|r| r.title.as_str())
            .collect::<Vec<_>>(),
        ["trend", "dog", "bad", "oversize", "last", "new"]
    );
}

fn check_clip(queue: &Queue, clip: &Clip) {
    assert_eq!(clip.url.as_deref(), Some("full/trend"));
    assert_eq!(clip.files.len(), 1);
    assert_eq!(clip.files[0].parent().unwrap(), queue.cache_dir());
    assert_eq!(fs::read(&clip.files[0]).unwrap(), b"full/trend");
    assert_eq!(clip.custom.len(), 2);
    for ((kind, data), expected) in clip.custom.iter().zip(["com.compuserve.gif", "image/gif"]) {
        assert_eq!(kind, expected);
        assert_eq!(&**data, b"full/trend");
    }
}

#[test]
fn enter_pastes_file_and_both_gif_types() {
    let mut f = Fixture::new();
    assert_eq!(f.row(0).actions.primary().shortcut, None);
    let effects = f.run(0, 0);
    let [Effect::Paste(clip)] = effects.as_slice() else {
        panic!()
    };
    check_clip(&f.queue, clip);
}

#[test]
fn cmd_enter_copies_file_and_both_gif_types() {
    let mut f = Fixture::new();
    assert_eq!(
        f.row(0).actions.iter().nth(1).unwrap().shortcut,
        Some(Shortcut("cmd+enter"))
    );
    let effects = f.run(0, 1);
    let [Effect::Copy(clip)] = effects.as_slice() else {
        panic!()
    };
    check_clip(&f.queue, clip);
}

#[test]
fn cmd_shift_c_copies_url() {
    let mut f = Fixture::new();
    assert_eq!(
        f.row(0).actions.iter().nth(2).unwrap().shortcut,
        Some(Shortcut("cmd+shift+c"))
    );
    assert!(matches!(&f.run(0,2)[..],[Effect::Copy(c)] if c.text.as_deref()==Some("full/trend")));
}

#[test]
fn download_failure_emits_hud() {
    assert!(
        matches!(&Fixture::new().run(2,0)[..],[Effect::Hud(msg)] if msg=="Couldn't download GIF")
    );
}

#[test]
fn beyond_25_mib_emits_hud() {
    let mut f = Fixture::new();
    assert!(matches!(&f.run(3,1)[..],[Effect::Hud(msg)] if msg=="Couldn't download GIF"));
    assert!(!f.queue.cache_dir().exists());
}

#[test]
fn recent_persists_in_use_order_before_trending() {
    let mut f = Fixture::new();
    f.run(0, 0);
    f.run(1, 1);
    f.run(0, 2);
    let (_, _, mut reopened, _registry) = f.queue.setup(f.fake.clone(), true);
    f.queue.settle(&mut *reopened);
    let [recent, trending] = sections(&*reopened) else {
        panic!()
    };
    assert_eq!(recent.title.as_deref(), Some("Recent"));
    assert_eq!(trending.title.as_deref(), Some("Trending"));
    assert_eq!(
        recent
            .items
            .iter()
            .map(|i| i.title.as_str())
            .collect::<Vec<_>>(),
        ["trend", "dog"]
    );
}

#[test]
fn customer_uuid_survives_reopen() {
    let f = Fixture::new();
    let (_, _, mut reopened, _registry) = f.queue.setup(f.fake.clone(), true);
    f.queue.settle(&mut *reopened);
    let calls = f.fake.calls.lock().unwrap();
    assert_eq!(calls[0].2, calls[1].2);
    assert_eq!(
        uuid::Uuid::parse_str(&calls[0].2)
            .unwrap()
            .get_version_num(),
        4
    );
}

#[test]
fn disk_lru_evicts_cold_file_within_budget() {
    let queue = Queue::new();
    let gif = Gif::with_provider(
        Settings {
            cache_max_mb: 1,
            ..Settings::default()
        },
        Arc::new(Fake::default()),
        queue.cache_dir(),
    );
    let download = |name| gif.0.download(&item(name)).unwrap().files.remove(0);
    let a = download("disk-a");
    let b = download("disk-b");
    // Control the ages so the hit on A must move it ahead of B even on coarse filesystems.
    for (path, age) in [(&a, 10), (&b, 20)] {
        fs::File::open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(age))
            .unwrap();
    }
    assert_eq!(download("disk-a"), a);
    let c = download("disk-c");
    assert!(a.exists() && !b.exists() && c.exists());
    let bytes: u64 = fs::read_dir(queue.cache_dir())
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    assert!(bytes <= MIB as u64);
}

#[test]
fn locale_requires_two_ascii_letters() {
    for locale in ["fr", "US"] {
        let parsed: Settings =
            serde_json::from_value(serde_json::json!({"locale":locale})).unwrap();
        assert_eq!(parsed.locale.as_deref(), Some(locale));
    }
    for locale in ["a", "eng", "en-US", "  ", "A1", "é", "a/"] {
        assert!(serde_json::from_value::<Settings>(serde_json::json!({"locale":locale})).is_err());
    }
}

fn page(names: &[&str], has_next: bool) -> Result<Page, String> {
    Ok(Page {
        items: names.iter().map(|s| item(s)).collect(),
        has_next,
    })
}

#[test]
fn pagination_skips_empty_and_duplicate_pages() {
    let mut f = Fixture::new();
    f.fake.pages.lock().unwrap().extend([
        page(&[], true),
        page(&["dog"], true),
        page(&["extra"], false),
    ]);
    let key = f.row(4).key.clone();
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    assert_eq!(f.row(5).title, "extra");
    assert_eq!(
        f.fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.1)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
}

#[test]
fn load_more_continues_after_three_extra_pages() {
    let mut f = Fixture::new();
    f.fake
        .pages
        .lock()
        .unwrap()
        .extend((0..4).map(|_| page(&["dog"], true)));
    let key = f.row(4).key.clone();
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    assert_eq!(f.fake.calls.lock().unwrap().len(), 5);
    activate_more(&mut f);
    assert_eq!(f.fake.calls.lock().unwrap().last().unwrap().1, 6);
    assert_eq!(f.row(5).title, "new");
}

#[test]
fn failed_next_page_preserves_grid_and_retries_on_reselection() {
    let mut f = Fixture::new();
    f.fake
        .pages
        .lock()
        .unwrap()
        .push_back(Err("offline".into()));
    let key = f.row(4).key.clone();
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    assert_eq!(f.row(4).key, key);
    assert_eq!(f.row(0).title, "trend");
    assert!(matches!(&f.queue.effects.lock().unwrap()[..],[Effect::Hud(msg)] if msg=="offline"));
    f.view.selected(None);
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    assert_eq!(f.row(5).title, "new");
    assert_eq!(
        f.fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.1)
            .collect::<Vec<_>>(),
        [1, 2, 2]
    );
}

fn long_grid(count: usize) -> Fixture {
    let queue = Queue::new();
    let fake = Arc::new(Fake::default());
    fake.pages.lock().unwrap().push_back(Ok(Page {
        items: (0..count).map(|n| item(&n.to_string())).collect(),
        has_next: false,
    }));
    let (_, host, mut view, _registry) = queue.setup(fake.clone(), true);
    queue.drain();
    assert!(view.poll());
    Fixture {
        _registry,
        queue,
        fake,
        host,
        view,
    }
}

#[test]
fn rapid_selection_fetches_only_final_detail() {
    let mut f = long_grid(24);
    for index in 0..20 {
        let key = f.row(index).key.clone();
        f.view.selected(Some(&key));
    }
    f.queue.settle(&mut *f.view);
    let urls = f.fake.urls.lock().unwrap();
    assert_eq!(
        urls.iter()
            .filter(|url| url.starts_with("full/"))
            .collect::<Vec<_>>(),
        ["full/19"]
    );
    let detail = f.view.detail(&f.row(19).key).unwrap();
    assert!(matches!(detail.image,Some(ImageSrc::Bytes{data,..}) if &*data==b"full/19"));
}

#[test]
fn thumbnails_stay_within_48_of_selection() {
    let mut f = long_grid(200);
    let key = f.row(120).key.clone();
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    let urls = f.fake.urls.lock().unwrap();
    let thumbs: HashSet<_> = urls
        .iter()
        .filter_map(|u| u.strip_prefix("tiny/"))
        .map(|s| s.parse::<usize>().unwrap())
        .collect();
    assert_eq!(thumbs, (72..=168).collect());
}

#[test]
fn refreshed_rows_release_evicted_thumbnails() {
    let mut f = long_grid(350);
    f.queue.settle(&mut *f.view);
    let Icon::Image(ImageSrc::Bytes { data, .. }) = &f.row(0).icon else {
        panic!()
    };
    let weak = Arc::downgrade(data);
    for index in [97, 194, 291] {
        let key = f.row(index).key.clone();
        f.view.selected(Some(&key));
        f.queue.settle(&mut *f.view);
    }
    assert!(matches!(f.row(0).icon, Icon::None));
    assert!(weak.upgrade().is_none());
}

#[test]
fn query_lru_preserves_refreshed_entry() {
    let queue = Queue::new();
    let fake = Arc::new(Fake::default());
    let (_, _, mut view, _registry) = queue.setup(fake.clone(), true);
    let mut search = |n| {
        view.set_query(&format!("q{n}"));
        queue.settle(&mut *view);
    };
    for n in 0..50 {
        search(n);
    }
    search(0);
    search(50);
    search(0);
    assert_eq!(fake.calls.lock().unwrap().len(), 51);
    search(1);
    let calls = fake.calls.lock().unwrap();
    assert_eq!(calls.len(), 52);
    assert_eq!(calls.last().unwrap().0, "q1");
}

#[test]
fn recent_keeps_latest_50_after_reopen() {
    let mut f = long_grid(51);
    for index in 0..51 {
        f.run(index, 2);
    }
    let (_, _, mut reopened, _registry) = f.queue.setup(f.fake.clone(), true);
    f.queue.settle(&mut *reopened);
    let recent = &sections(&*reopened)[0];
    assert_eq!(recent.title.as_deref(), Some("Recent"));
    assert_eq!(recent.items.len(), 50);
    assert_eq!(recent.items[0].title, "50");
    assert_eq!(recent.items[49].title, "1");
}

#[test]
fn cleanup_failure_still_returns_usable_clip() {
    let queue = Queue::new();
    let (gif, _, mut view, _registry) = queue.setup(Arc::default(), true);
    queue.settle(&mut *view);
    let mut attempted = false;
    let clip = gif
        .0
        .download_with(
            &item("trend"),
            |path| fs::File::open(path),
            |path, _| {
                assert!(path.is_file());
                attempted = true;
                Err(std::io::ErrorKind::PermissionDenied.into())
            },
        )
        .unwrap();
    assert!(attempted);
    check_clip(&queue, &clip);
}

#[test]
fn changing_selection_releases_previous_detail() {
    let mut f = Fixture::new();
    let key = f.row(0).key.clone();
    f.view.selected(Some(&key));
    f.queue.settle(&mut *f.view);
    let Some(ImageSrc::Bytes { data, .. }) = f.view.detail(&key).unwrap().image else {
        panic!()
    };
    assert_eq!(&*data, b"full/trend");
    let previous = Arc::downgrade(&data);
    drop(data);
    let next = f.row(1).key.clone();
    f.view.selected(Some(&next));
    assert!(previous.upgrade().is_none());
    f.queue.settle(&mut *f.view);
    assert!(
        matches!(f.view.detail(&next).unwrap().image,Some(ImageSrc::Bytes{data,..}) if &*data==b"full/dog")
    );
}

fn activate_more(f: &mut Fixture) {
    let rows = &sections(&*f.view)[0].items;
    assert_eq!(rows.len(), 6);
    let more = rows.last().unwrap();
    assert_eq!(more.title, "Load More");
    assert!(matches!(more.icon, Icon::Symbol("gif")));
    let action = payload(more, 0);
    assert_eq!(&*action.0, "more");
    assert!(matches!(f.view.perform(action,&f.host),Outcome::Done(e) if e.is_empty()));
    assert_eq!(sections(&*f.view)[0].items.len(), 5);
    f.queue.settle(&mut *f.view);
    assert_eq!(sections(&*f.view)[0].items.len(), 6);
}

#[test]
fn load_more_retries_failed_second_page_without_reselection() {
    let mut f = Fixture::new();
    f.fake
        .pages
        .lock()
        .unwrap()
        .push_back(Err("offline".into()));
    let last = f.row(4).key.clone();
    f.view.selected(Some(&last));
    f.queue.settle(&mut *f.view);
    activate_more(&mut f);
    assert_eq!(f.row(5).title, "new");
    assert_eq!(
        f.fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.1)
            .collect::<Vec<_>>(),
        [1, 2, 2]
    );
}

#[test]
fn schema_defaults_and_changes_round_trip_through_toml() {
    use settings::{FieldKind, SettingValue, validate};
    let schema = settings_schema();
    assert_eq!(schema.fields.len(), 4);
    let mut defaults = toml::Table::new();
    let mut changed = toml::Table::new();
    for field in &schema.fields {
        let key = field.key.as_str();
        assert!(!field.label.is_empty() && !field.help.is_empty() && !field.help.contains('\n'));
        let other = match (key, &field.kind) {
            ("api_key", FieldKind::Secret { account }) if account == "gif.api_key" => {
                SettingValue::String("test-only".into())
            }
            ("content_filter", FieldKind::Choice(options)) => {
                assert_eq!(
                    options.iter().map(|(v, _)| v.as_str()).collect::<Vec<_>>(),
                    ["off", "low", "medium", "high"]
                );
                SettingValue::String("high".into())
            }
            ("locale", FieldKind::Validated { .. }) => SettingValue::String("fr".into()),
            ("cache_max_mb", FieldKind::Number { integer: true, .. }) => SettingValue::Integer(42),
            _ => panic!("unexpected setting: {key}"),
        };
        for (table, value) in [(&mut defaults, &field.default), (&mut changed, &other)] {
            validate(&schema, key, value).unwrap();
            let toml_value = match value {
                SettingValue::String(text) => toml::Value::String(text.clone()),
                SettingValue::Integer(n) => toml::Value::Integer(*n),
                _ => panic!("unexpected value type"),
            };
            assert!(table.insert(key.into(), toml_value).is_none());
        }
    }
    let parse = |section: &toml::Table| {
        toml::from_str::<Settings>(&toml::to_string(section).unwrap()).unwrap()
    };
    assert!(parse(&defaults) == Settings::default());
    assert!(
        parse(&changed)
            == Settings {
                api_key: Some("test-only".into()),
                content_filter: ContentFilter::High,
                locale: Some("fr".into()),
                cache_max_mb: 42,
            }
    );
    assert!(validate(&schema, "cache_max_mb", &SettingValue::Integer(-1)).is_err());
    assert!(toml::from_str::<Settings>("locale = 'en-US'").is_err());
}

#[test]
fn replacement_stops_pending_timers_previews_and_actions() {
    let queue = Queue::new();
    let fake = Arc::new(Fake::default());
    let (old, host, mut grid, registry) = queue.setup(fake.clone(), true);
    queue.drain();
    assert!(grid.poll()); // Queues thumbnails.
    let paste = payload(&sections(&*grid)[0].items[0], 0);
    grid.perform(paste, &host);
    let mut search = old.open(&CommandId("search"), host).unwrap();
    search.set_query("deferred");
    assert!(!queue.deferred.lock().unwrap().is_empty());
    let replacement = Arc::new(Gif::with_provider(
        Settings::default(),
        fake.clone(),
        queue.cache_dir(),
    ));
    registry.replace(replacement).unwrap();
    assert!(!grid.poll());
    grid.set_query("retired");
    queue.settle(&mut *search);
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    assert_eq!(fake.downloads.load(Ordering::Relaxed), 0);
    assert!(queue.effects.lock().unwrap().is_empty());
    let new = registry
        .open(&CommandRef {
            plugin: PluginId("gif"),
            command: CommandId("search"),
        })
        .outcome
        .unwrap();
    assert_eq!(sections(&*new)[0].items[0].title, "Add a Klipy API key");
}

#[test]
fn replacement_discards_in_flight_search() {
    let queue = Queue::new();
    let (started, entered) = std::sync::mpsc::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let fake = Arc::new(Fake {
        old_search: Some((started, Mutex::new(resume))),
        ..Fake::default()
    });
    let (old, _, mut view, registry) = queue.setup(fake.clone(), true);
    view.set_query("old");
    let worker = std::thread::spawn(queue.deferred_job());
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    registry
        .replace(Arc::new(Gif::with_provider(
            Settings::default(),
            fake,
            queue.cache_dir(),
        )))
        .unwrap();
    let wakes = queue.wakes.load(Ordering::Relaxed);
    release.send(()).unwrap();
    worker.join().unwrap();
    queue.drain();
    assert_eq!(queue.wakes.load(Ordering::Relaxed), wakes);
    assert!(old.0.results.lock().unwrap().is_empty());
    assert!(!view.poll());
}

#[test]
fn startup_queues_eviction_and_respects_zero_budget() {
    let queue = Queue::new();
    let cache = queue.cache_dir();
    fs::create_dir_all(&cache).unwrap();
    let gif = cache.join("old.gif");
    let unrelated = cache.join("other.txt");
    fs::write(&gif, b"gif").unwrap();
    fs::write(&unrelated, b"text").unwrap();
    let plugin = Gif::with_provider(
        Settings {
            cache_max_mb: 0,
            ..Settings::default()
        },
        Arc::new(Fake::default()),
        cache,
    );
    let registry = Registry::new(vec![Arc::new(plugin)], queue.clone()).unwrap();
    registry.start();
    assert!(gif.exists(), "startup must defer disk cleanup");
    queue.drain();
    assert!(!gif.exists());
    assert!(unrelated.exists());
}

#[test]
fn vanished_hit_is_downloaded_again() {
    let queue = Queue::new();
    let fake = Arc::new(Fake::default());
    let (gif, _, _, _registry) = queue.setup(fake.clone(), true);
    let target = item("trend");
    gif.0.download(&target).unwrap();
    let clip = gif
        .0
        .download_with(
            &target,
            |path| {
                // Evict after the metadata hit but before the file is opened.
                fs::remove_file(path).unwrap();
                fs::File::open(path)
            },
            |_, _| Ok(()),
        )
        .unwrap();
    assert_eq!(fake.downloads.load(Ordering::Relaxed), 2);
    check_clip(&queue, &clip);
    queue.drain();
}
