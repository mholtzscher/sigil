use super::*;
use sigil_core::{
    Accessory, CommandRef, Effect, PluginId, Registry, Run, Screen, Section, Services, Shortcut,
};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

pub const TOKEN: &str = "test-only-github-token";
pub type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
pub struct Fake {
    pub pages: usize,
    pub calls: AtomicUsize,
    pub fail_at: AtomicUsize,
    pub unauthorized_at: AtomicUsize,
    custom_prs: Mutex<Option<PrGroups>>,
    pub interrupt: Mutex<Option<(usize, Job)>>,
}
pub fn repo(name: String, pushed_at: Option<String>) -> Repo {
    Repo {
        name_with_owner: name.clone(),
        url: format!("https://github.com/{name}"),
        description: Some("App".into()),
        private: true,
        fork: true,
        pushed_at,
    }
}
pub fn pr(number: u64) -> Pr {
    Pr {
        repo: "org/app0".into(),
        number,
        title: format!("Fix issue {number}"),
        url: format!("https://github.com/org/app0/pull/{number}"),
        branch: format!("patch-{number}"),
        draft: true,
        checks: Checks::Passing,
        review: Review::Approved,
        updated_at: String::new(),
    }
}
impl Fake {
    fn request(&self) -> Result<(), Error> {
        let n = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
        let mut hook = self.interrupt.lock().unwrap();
        if hook.as_ref().is_some_and(|(at, _)| *at == n) {
            let (_, job) = hook.take().unwrap();
            drop(hook);
            job();
        }
        if self.unauthorized_at.load(Ordering::Relaxed) == n {
            Err(Error::Unauthorized)
        } else if self.fail_at.load(Ordering::Relaxed) == n {
            Err(Error::Network)
        } else {
            Ok(())
        }
    }
    fn page(&self, after: Option<&str>, offset: usize) -> Result<RepoPage, Error> {
        self.request()?;
        let page = after.map_or(0, |s| s.parse::<usize>().unwrap());
        let i = page + offset;
        let name = format!("org/app{i}");
        Ok(RepoPage {
            repos: vec![repo(name, Some(format!("2026-01-01T00:00:{i:02}Z")))],
            next: (page + 1 < self.pages).then(|| (page + 1).to_string()),
        })
    }
}
impl Provider for Fake {
    fn viewer(&self) -> Result<String, Error> {
        self.request()?;
        Ok("viewer".into())
    }
    fn viewer_repos(&self, after: Option<&str>) -> Result<RepoPage, Error> {
        self.page(after, 0)
    }
    fn org_repos(&self, org: &str, after: Option<&str>) -> Result<RepoPage, Error> {
        assert_eq!(org, "org");
        self.page(after, 1)
    }
    fn pull_requests(&self) -> Result<PrGroups, Error> {
        self.request()?;
        if let Some(prs) = self.custom_prs.lock().unwrap().clone() {
            return Ok(prs);
        }
        let n = self.pages as u64;
        Ok(PrGroups {
            review_requested: vec![pr(n)],
            mine: vec![pr(n), pr(n + 1)],
            assigned: vec![pr(n + 1), pr(n), pr(n + 2)],
        })
    }
}

pub struct Queue {
    dir: tempfile::TempDir,
    pub jobs: Mutex<VecDeque<Job>>,
    pub timers: Mutex<VecDeque<(Duration, Job)>>,
    effects: Mutex<Vec<Effect>>,
}
impl Services for Queue {
    fn spawn(&self, j: Job) {
        self.jobs.lock().unwrap().push_back(j)
    }
    fn spawn_after(&self, d: Duration, j: Job) {
        self.timers.lock().unwrap().push_back((d, j))
    }
    fn emit(&self, _: PluginId, effects: Vec<Effect>) {
        self.effects.lock().unwrap().extend(effects)
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.dir.path().to_owned()
    }
    fn cache_dir(&self) -> PathBuf {
        self.dir.path().join("cache")
    }
}
impl Queue {
    pub fn settle(&self) {
        loop {
            let Some(job) = self.jobs.lock().unwrap().pop_front() else {
                break;
            };
            job();
        }
    }
    pub fn tick(&self) {
        let (delay, job) = self.timers.lock().unwrap().pop_front().unwrap();
        assert_eq!(delay, Duration::from_secs(7 * 60));
        job();
    }
}

pub struct Trial {
    pub queue: Arc<Queue>,
    pub registry: Arc<Registry>,
    pub fake: Arc<Fake>,
    pub plugin: Arc<GitHub>,
    pub host: Host,
}
pub fn plugin(provider: Arc<dyn Provider>, token: Option<&str>) -> Arc<GitHub> {
    plugin_with_orgs(provider, token, vec!["org".into()])
}
pub fn plugin_with_orgs(
    provider: Arc<dyn Provider>,
    token: Option<&str>,
    orgs: Vec<String>,
) -> Arc<GitHub> {
    Arc::new(GitHub::with_provider(
        Settings {
            token: token.map(String::from),
            orgs,
            refresh_minutes: 7,
        },
        provider,
    ))
}
impl Trial {
    pub fn new(pages: usize, token: Option<&str>) -> Self {
        let dir = tempfile::Builder::new()
            .tempdir_in("/dev/shm")
            .or_else(|_| tempfile::tempdir())
            .unwrap();
        let queue = Arc::new(Queue {
            dir,
            jobs: Mutex::default(),
            timers: Mutex::default(),
            effects: Mutex::default(),
        });
        let fake = Arc::new(Fake {
            pages,
            ..Default::default()
        });
        let plugin = plugin(fake.clone(), token);
        let registry = Arc::new(Registry::new(vec![plugin.clone()], queue.clone()).unwrap());
        registry.start();
        let host = registry.host(PluginId("github"));
        Self {
            queue,
            registry,
            fake,
            plugin,
            host,
        }
    }
    pub fn open(&self, id: &'static str) -> Box<dyn View> {
        self.plugin.open(&CommandId(id), self.host.clone()).unwrap()
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        self.queue.jobs.lock().unwrap().clear();
        self.queue.timers.lock().unwrap().clear();
    }
}

pub fn sections(view: &dyn View) -> &[Section] {
    let Screen::List { sections } = view.screen() else {
        panic!("expected list")
    };
    let mut keys = HashSet::new();
    for section in sections {
        assert!(!section.items.is_empty());
        for item in &section.items {
            assert!(keys.insert(&item.key), "duplicate key {:?}", item.key);
        }
    }
    sections
}
fn first(view: &dyn View) -> &Item {
    &sections(view)[0].items[0]
}
pub fn payload(item: &Item) -> Payload {
    let Run::Plugin(p) = &item.actions.primary().run else {
        panic!("expected payload")
    };
    p.clone()
}
pub enum Target<'a> {
    Open(&'a str),
    Copy(&'a str),
    Callback(&'a str),
    Settings,
}
pub fn actions(item: &Item, expected: &[(&str, Target<'_>)]) {
    assert_eq!(item.actions.len(), expected.len());
    for (action, (title, target)) in item.actions.iter().zip(expected) {
        assert_eq!(action.title, *title);
        assert_eq!(
            action.shortcut,
            (*title == "Copy URL").then_some(Shortcut("cmd+shift+c"))
        );
        match (&action.run, target) {
            (Run::Effect(Effect::OpenUrl(url)), Target::Open(want)) => assert_eq!(url, want),
            (Run::Effect(Effect::Copy(clip)), Target::Copy(want)) => {
                assert_eq!(clip.text.as_deref(), Some(*want))
            }
            (Run::Plugin(p), Target::Callback(want)) => assert_eq!(p.0.as_ref(), *want),
            (Run::Effect(Effect::OpenCommand(c)), Target::Settings) => assert_eq!(
                *c,
                CommandRef {
                    plugin: PluginId("sigil"),
                    command: CommandId("settings")
                }
            ),
            _ => panic!("unexpected action {action:?}"),
        }
    }
}
pub fn tags(item: &Item) -> Vec<&str> {
    item.accessories
        .iter()
        .map(|a| match a {
            Accessory::Tag(tag) => tag.as_str(),
            _ => panic!("expected tag"),
        })
        .collect()
}
#[test]
fn view_no_token() {
    for token in [None, Some(""), Some("   ")] {
        let t = Trial::new(1, token);
        for id in ["repos", "prs"] {
            let v = t.open(id);
            assert_eq!(sections(&*v).len(), 1);
            let item = first(&*v);
            assert_eq!(item.title, "Add a GitHub token");
            actions(item, &[("Open Settings", Target::Settings)]);
        }
        t.queue.settle();
        assert_eq!(t.fake.calls.load(Ordering::Relaxed), 0);
        assert!(t.queue.timers.lock().unwrap().is_empty());
    }
}

#[test]
fn view_suggestions() {
    let t = Trial::new(2, Some(TOKEN));
    t.queue.settle();
    for text in ["gh", "gh ", "gh pr", "github cats", "pr cats", "cats"] {
        assert!(t.plugin.suggest(&Query::new(text)).is_empty())
    }
    for (text, label, title, query, hit) in [
        (
            "Gh  app1",
            "GitHub repositories",
            "Search Repositories",
            "app1",
            "org/app1",
        ),
        (
            "GH Pr #3",
            "pull requests",
            "Pull Requests",
            "#3",
            "#3 Fix issue 3",
        ),
    ] {
        let items = t.plugin.suggest(&Query::new(text));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, format!("Search {label} for “{query}”"));
        let v = t.plugin.perform(payload(&items[0]), &t.host).unwrap();
        assert_eq!(v.title(), title);
        assert_eq!(v.initial_query(), query);
        assert_eq!(first(&*v).title, hit);
    }
}

#[test]
fn view_repositories() {
    let t = Trial::new(2, Some(TOKEN));
    let mut v = t.open("repos");
    assert_eq!(first(&*v).title, "Loading from GitHub…");
    t.queue.settle();
    assert!(v.poll());
    assert!(!v.poll());
    assert_eq!(first(&*v).title, "org/app2");
    v.set_query("app0");
    let item = first(&*v);
    assert_eq!(item.subtitle.as_deref(), Some("App"));
    assert_eq!(tags(item), ["Private", "Fork"]);
    actions(
        item,
        &[
            ("Open in Browser", Target::Callback("open:org/app0")),
            ("Copy URL", Target::Copy("https://github.com/org/app0")),
            (
                "Copy Clone Command",
                Target::Copy("git clone https://github.com/org/app0.git"),
            ),
            (
                "Open Pull Requests",
                Target::Open("https://github.com/org/app0/pulls"),
            ),
            (
                "Open Issues",
                Target::Open("https://github.com/org/app0/issues"),
            ),
            (
                "Open Actions",
                Target::Open("https://github.com/org/app0/actions"),
            ),
        ],
    );
    let p = payload(item);
    let Outcome::Done(effects) = v.perform(p, &t.host) else {
        panic!()
    };
    assert!(matches!(&effects[..],[Effect::OpenUrl(url)] if url=="https://github.com/org/app0"));
    assert!(v.poll());
    v.set_query("app");
    assert_eq!(sections(&*v)[0].title.as_deref(), Some("Results"));
    assert_eq!(first(&*v).title, "org/app0");
    v.set_query("");
    let s = sections(&*v);
    assert_eq!(s[0].title.as_deref(), Some("Recent"));
    assert_eq!(s[1].title.as_deref(), Some("Repositories"));
    assert_eq!(s[1].items[0].title, "org/app2");
}

#[test]
fn view_prs() {
    let t = Trial::new(2, Some(TOKEN));
    t.queue.settle();
    let mut v = t.open("prs");
    assert_eq!(
        sections(&*v)
            .iter()
            .map(|s| s.title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["Review Requested", "Created by Me", "Assigned to Me"]
    );
    let item = first(&*v);
    assert_eq!(item.title, "#2 Fix issue 2");
    assert_eq!(item.subtitle.as_deref(), Some("org/app0 · patch-2"));
    assert_eq!(tags(item), ["✓", "Approved", "Draft"]);
    actions(
        item,
        &[
            (
                "Open in Browser",
                Target::Open("https://github.com/org/app0/pull/2"),
            ),
            (
                "Copy URL",
                Target::Copy("https://github.com/org/app0/pull/2"),
            ),
            ("Copy Branch", Target::Copy("patch-2")),
            (
                "Copy Checkout Command",
                Target::Copy("gh pr checkout 2 -R org/app0"),
            ),
        ],
    );
    for (q, n) in [
        ("org/app0", 3),
        ("fix", 3),
        ("#3", 1),
        ("patch-4", 1),
        ("absent", 0),
    ] {
        v.set_query(q);
        assert_eq!(sections(&*v).len(), n, "{q}");
    }
}

#[test]
fn view_offline_and_retry() {
    for (id, expected) in [("repos", "org/app1"), ("prs", "#1 Fix issue 1")] {
        let t = Trial::new(1, Some(TOKEN));
        t.queue.settle();
        let next = plugin(t.fake.clone(), Some(TOKEN));
        t.fake.fail_at.store(5, Ordering::Relaxed);
        t.registry.replace(next.clone()).unwrap();
        t.queue.settle();
        let host = t.registry.host(PluginId("github"));
        let mut v = next.open(&CommandId(id), host.clone()).unwrap();
        assert_eq!(first(&*v).title, "Couldn't refresh: Can't reach GitHub");
        assert_eq!(sections(&*v)[1].items[0].title, expected);
        assert!(t.queue.jobs.lock().unwrap().is_empty());
        let retry = payload(first(&*v));
        v.perform(retry, &host);
        assert_eq!(t.queue.jobs.lock().unwrap().len(), 1);
        t.queue.settle();
        assert_eq!(t.fake.calls.load(Ordering::Relaxed), 9);
        assert!(v.poll());
        assert_eq!(first(&*v).title, expected);
    }
}

#[test]
fn unauthorized_removes_cached_and_visible_items() {
    let t = Trial::new(1, Some(TOKEN));
    t.queue.settle();
    let path = t.host.cache_dir().join("catalog.json");
    assert!(path.exists());
    let mut v = t.open("repos");
    assert_eq!(first(&*v).title, "org/app1");
    t.fake.unauthorized_at.store(8, Ordering::Relaxed);
    t.queue.tick();
    t.queue.settle();
    assert!(matches!(
        t.plugin.0.state().as_ref(),
        sync::State::Failed(Error::Unauthorized)
    ));
    assert!(!path.exists());
    assert!(v.poll());
    assert_eq!(sections(&*v).len(), 1);
    assert_eq!(first(&*v).title, "GitHub rejected the token");
}

#[test]
fn no_token_preserves_catalog_for_keychain_startup() {
    let t = Trial::new(1, None);
    let path = t.host.cache_dir().join("catalog.json");
    fs::write(&path, b"old catalog").unwrap();
    t.registry.replace(plugin(t.fake.clone(), None)).unwrap();
    t.queue.settle();
    assert_eq!(fs::read(path).unwrap(), b"old catalog");
    assert_eq!(t.fake.calls.load(Ordering::Relaxed), 0);
}

#[test]
fn view_pr_ranking_and_independent_fields() {
    let t = Trial::new(1, Some(TOKEN));
    let pr = |number, title: &str| Pr {
        repo: "org/repo".into(),
        number,
        title: title.into(),
        url: format!("https://github.com/org/repo/pull/{number}"),
        branch: "feature".into(),
        draft: false,
        checks: Checks::None,
        review: Review::None,
        updated_at: String::new(),
    };
    *t.fake.custom_prs.lock().unwrap() = Some(PrGroups {
        mine: vec![pr(1, "a long batch"), pr(2, "abc")],
        ..Default::default()
    });
    t.queue.settle();
    let mut v = t.open("prs");
    t.plugin.0.record_open(&t.host, "org/app0");
    assert!(!v.poll());
    v.set_query("abc");
    assert_eq!(sections(&*v)[0].items.len(), 2);
    assert_eq!(first(&*v).title, "#2 abc");
    v.set_query("abcfeature");
    assert!(sections(&*v).is_empty());
}

#[test]
fn view_failed_without_cache_retries() {
    let t = Trial::new(1, Some(TOKEN));
    let mut v = t.open("repos");
    t.fake.fail_at.store(2, Ordering::Relaxed);
    t.queue.settle();
    assert!(v.poll());
    assert_eq!(first(&*v).title, "Can't reach GitHub");
    assert_eq!(first(&*v).actions.primary().title, "Retry");
    let retry = payload(first(&*v));
    v.perform(retry, &t.host);
    assert!(v.poll());
    assert_eq!(first(&*v).title, "Loading from GitHub…");
    t.queue.settle();
    assert!(v.poll());
    assert_eq!(first(&*v).title, "org/app1");
}

#[test]
fn view_score_precedes_recent() {
    let t = Trial::new(12, Some(TOKEN));
    t.queue.settle();
    t.plugin.0.record_open(&t.host, "org/app10");
    let mut v = t.open("repos");
    v.set_query("app0");
    assert_eq!(first(&*v).title, "org/app0");
    assert_eq!(sections(&*v)[0].items[1].title, "org/app10");
}
