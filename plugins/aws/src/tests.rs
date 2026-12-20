use super::*;
use sigil_core::{Effect, PluginId, Registry, Run, Screen, Services, Shortcut};
use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed},
    },
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Reply {
    Pending,
    SlowDown,
    #[default]
    Ready,
    Denied,
    Expired,
    Limited,
    Unauthorized,
    Repeat,
    Endless,
}

#[derive(Default)]
pub struct Fake {
    pub reply: Mutex<Reply>,
    pub calls: AtomicUsize,
    pub accounts: AtomicUsize,
    pub roles: AtomicUsize,
    pub role_reply: Mutex<Option<Reply>>,
    pub timing: Mutex<Option<(u64, u64)>>,
    pub throttles: AtomicUsize,
}
pub const VERIFY: &str = "https://example.org/verify?code=ABCD";
impl Fake {
    fn throttled(&self, attempt: usize) -> bool {
        let n = self.throttles.load(Relaxed);
        attempt % (n + 1) < n
    }
    fn request(&self) -> Reply {
        self.calls.fetch_add(1, Relaxed);
        *self.reply.lock().unwrap()
    }
}
fn page(reply: Reply, next: Option<&str>) -> (usize, Option<String>) {
    let n = next.map_or(0, |s| s.parse().unwrap());
    (
        n,
        match reply {
            Reply::Repeat => Some("1".into()),
            Reply::Endless => Some((n + 1).to_string()),
            _ => Some(if n == 0 { "1".into() } else { String::new() }),
        },
    )
}
impl Provider for Fake {
    fn register_client(&self, _: &str) -> Result<ClientRegistration, Error> {
        self.request();
        Ok(ClientRegistration {
            client_id: "client".into(),
            client_secret: "secret-marker".into(),
        })
    }
    fn start_device_authorization(
        &self,
        _: &str,
        _: &ClientRegistration,
        _: &str,
    ) -> Result<DeviceAuth, Error> {
        self.request();
        let (expires_in_secs, interval_secs) = self.timing.lock().unwrap().unwrap_or((30, 2));
        Ok(DeviceAuth {
            device_code: "device-marker".into(),
            user_code: "ABCD".into(),
            verification_uri: "https://example.org/verify".into(),
            verification_uri_complete: VERIFY.into(),
            expires_in_secs,
            interval_secs,
        })
    }
    fn poll_token(
        &self,
        _: &str,
        _: &ClientRegistration,
        device: &str,
    ) -> Result<TokenPoll, Error> {
        assert_eq!(device, "device-marker");
        match self.request() {
            Reply::Denied => Err(Error::AccessDenied),
            Reply::Expired => Err(Error::ExpiredToken),
            Reply::Pending => Ok(TokenPoll::Pending),
            Reply::SlowDown => Ok(TokenPoll::SlowDown),
            _ => Ok(TokenPoll::Ready {
                access_token: "token-marker".into(),
            }),
        }
    }
    fn list_accounts(
        &self,
        _: &str,
        token: &str,
        next: Option<&str>,
    ) -> Result<AccountPage, Error> {
        assert_eq!(token, "token-marker");
        let attempt = self.accounts.fetch_add(1, Relaxed);
        let reply = self.request();
        if reply == Reply::Limited || self.throttled(attempt) {
            return Err(Error::RateLimited);
        }
        let (n, next_token) = page(reply, next);
        Ok(AccountPage {
            accounts: vec![Account {
                account_id: format!("{n:012}"),
                account_name: if n == 0 {
                    "Production".into()
                } else {
                    format!("Sandbox{n}")
                },
                email_address: String::new(),
            }],
            next_token,
        })
    }
    fn list_account_roles(
        &self,
        _: &str,
        token: &str,
        _: &str,
        next: Option<&str>,
    ) -> Result<RolePage, Error> {
        assert_eq!(token, "token-marker");
        let attempt = self.roles.fetch_add(1, Relaxed);
        if self.throttled(attempt) {
            return Err(Error::RateLimited);
        }
        let reply = self.request();
        let reply = self.role_reply.lock().unwrap().unwrap_or(reply);
        if reply == Reply::Limited {
            return Err(Error::RateLimited);
        }
        if reply == Reply::Unauthorized {
            return Err(Error::Unauthorized);
        }
        let (n, next_token) = page(reply, next);
        Ok(RolePage {
            role_names: vec![format!("Role{n}")],
            next_token,
        })
    }
}

type Job = Box<dyn FnOnce() + Send>;
pub struct Work {
    pub id: usize,
    pub delay: Duration,
    pub run: Job,
}
pub struct Queue {
    dir: tempfile::TempDir,
    pub jobs: Mutex<Vec<Work>>,
    pub serial: AtomicUsize,
    pub effects: Mutex<Vec<Effect>>,
    pub wakes: AtomicUsize,
}
impl Services for Queue {
    fn spawn(&self, job: Job) {
        self.spawn_after(Duration::ZERO, job)
    }
    fn spawn_after(&self, delay: Duration, run: Job) {
        let id = self.serial.fetch_add(1, Relaxed) + 1;
        self.jobs.lock().unwrap().push(Work { id, delay, run });
    }
    fn emit(&self, id: PluginId, effects: Vec<Effect>) {
        assert_eq!(id, PluginId("aws"));
        self.effects.lock().unwrap().extend(effects)
    }
    fn wake(&self) {
        self.wakes.fetch_add(1, Relaxed);
    }
    fn data_dir(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    fn cache_dir(&self) -> PathBuf {
        self.dir.path().join("cache")
    }
}
impl Queue {
    pub fn latest(&self) {
        let work = self.jobs.lock().unwrap().pop().unwrap();
        (work.run)()
    }
}
pub fn settings() -> Settings {
    Settings {
        start_url: Some("https://example.awsapps.com/start".into()),
        region: Some("us-east-1".into()),
        ..Default::default()
    }
}
pub struct Trial {
    pub queue: Arc<Queue>,
    pub fake: Arc<Fake>,
    pub now: Arc<AtomicI64>,
    pub registry: Registry,
    pub aws: Arc<Aws>,
    pub host: Host,
}
fn plugin(settings: Settings, fake: Arc<Fake>, now: Arc<AtomicI64>) -> Arc<Aws> {
    Arc::new(Aws::with_provider_and_clock(
        settings,
        fake,
        Arc::new(move || now.load(Relaxed)),
    ))
}
impl Trial {
    pub fn new(settings: Settings) -> Self {
        let queue = Arc::new(Queue {
            dir: tempfile::tempdir_in("/dev/shm")
                .or_else(|_| tempfile::tempdir())
                .unwrap(),
            jobs: Mutex::default(),
            effects: Mutex::default(),
            wakes: AtomicUsize::default(),
            serial: AtomicUsize::default(),
        });
        let fake = Arc::new(Fake::default());
        let now = Arc::new(AtomicI64::new(100));
        let aws = plugin(settings, fake.clone(), now.clone());
        let registry = Registry::new(vec![aws.clone()], queue.clone()).unwrap();
        registry.start();
        if aws.0.portal.is_some() {
            queue.latest()
        }
        assert_eq!(fake.calls.load(Relaxed), 0);
        let host = registry.host(PluginId("aws"));
        Self {
            queue,
            fake,
            now,
            registry,
            aws,
            host,
        }
    }
    pub fn replace(&mut self, settings: Settings) {
        self.aws = plugin(settings, self.fake.clone(), self.now.clone());
        self.registry.replace(self.aws.clone()).unwrap();
        self.host = self.registry.host(PluginId("aws"));
        self.queue.latest();
    }
    pub fn root(&self) -> Vec<Arc<Item>> {
        self.registry
            .search_job(Query::new("aws"), Default::default(), 2000)()
        .into_iter()
        .map(|hit| hit.data)
        .filter(|i| i.key.as_str().starts_with("env/"))
        .collect()
    }
    fn open(&self, id: &'static str) -> Box<dyn View> {
        self.aws.open(&CommandId(id), self.host.clone()).unwrap()
    }
    pub fn sync(&self, reply: Reply) {
        *self.fake.reply.lock().unwrap() = reply;
        self.open("sync");
        self.queue.latest();
        self.queue.latest();
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        self.queue
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear()
    }
}
fn rows(v: &dyn View) -> Vec<&Item> {
    let Screen::List { sections } = v.screen() else {
        panic!("expected list")
    };
    sections.iter().flat_map(|s| &s.items).collect()
}
fn actions<'a>(i: &'a Item, names: &[&str]) -> Vec<&'a Action> {
    let a = i.actions.iter().collect::<Vec<_>>();
    assert_eq!(
        a.iter().map(|x| x.title.as_ref()).collect::<Vec<_>>(),
        names
    );
    a
}
#[test]
fn manifest_and_unconfigured_sync() {
    let t = Trial::new(Settings::default());
    let m = t.aws.manifest();
    assert_eq!(m.id, PluginId("aws"));
    assert_eq!(
        m.commands.iter().map(|c| c.id.0).collect::<Vec<_>>(),
        ["environments", "sync"]
    );
    assert!(
        m.commands
            .iter()
            .all(|c| matches!(c.icon, Icon::Symbol("cloud")))
    );
    let v = t.open("sync");
    let i = rows(&*v)[0];
    assert_eq!(i.title, "Configure AWS start page");
    assert!(
        matches!(&actions(i,&["Open Settings"])[0].run,Run::Effect(Effect::OpenCommand(c)) if c.plugin.0=="sigil" && c.command.0=="settings")
    );
    assert!(t.queue.jobs.lock().unwrap().is_empty());
}
#[test]
fn browser_approval_survives_dismissal() {
    let t = Trial::new(settings());
    let mut v = t.open("environments");
    assert_eq!(rows(&*v)[0].title, "Sync AWS Environments");
    drop(t.open("sync"));
    assert!(v.poll());
    assert_eq!(rows(&*v)[0].title, "Starting AWS sign-in…");
    actions(rows(&*v)[0], &["Cancel Sync"]);
    drop(v);
    t.queue.latest();
    let mut v = t.open("environments");
    let i = rows(&*v)[0];
    assert!(i.title.contains("ABCD"));
    let a = actions(
        i,
        &[
            "Open Browser Again",
            "Copy Verification Code",
            "Cancel Sync",
        ],
    );
    assert!(matches!(&a[0].run,Run::Effect(Effect::OpenUrl(u)) if u==VERIFY));
    assert!(matches!(&a[1].run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some("ABCD")));
    let Run::Plugin(p) = a[2].run.clone() else {
        panic!()
    };
    v.perform(p, &t.host);
    assert!(v.poll());
    t.queue.latest();
    assert_eq!(rows(&*v)[0].title, "Sync AWS Environments");
    assert!(!v.poll());
}
#[test]
fn fetching_and_empty_catalog() {
    let mut snapshot = SyncSnapshot {
        phase: SyncPhase::Fetching,
        catalog: None,
    };
    let view = |s| view::Environments::new(Aws::with_snapshot(settings(), s).0, String::new());
    let v = view(snapshot.clone());
    assert_eq!(rows(&v)[0].title, "Syncing AWS environments…");
    actions(rows(&v)[0], &["Cancel Sync"]);
    snapshot.phase = SyncPhase::Idle;
    snapshot.catalog = Some(Catalog {
        version: CATALOG_VERSION,
        start_url: settings().start_url.unwrap(),
        region: "us-east-1".into(),
        synced_at_unix: 1,
        environments: vec![],
    });
    assert_eq!(rows(&view(snapshot))[0].title, "No AWS environments found");
}
fn check_actions(i: &Item) {
    let a = actions(
        i,
        &[
            "Open Console",
            "Copy Console URL",
            "Copy Account ID",
            "Open AWS Start Page",
        ],
    );
    let url = "https://example.awsapps.com/start/#/console?account_id=000000000000&role_name=Role0";
    assert!(matches!(&a[0].run,Run::Effect(Effect::OpenUrl(u)) if u==url));
    assert_eq!(a[1].shortcut, Some(Shortcut("cmd+shift+c")));
    assert!(matches!(&a[1].run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some(url)));
    assert!(
        matches!(&a[2].run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some("000000000000"))
    );
    assert!(
        matches!(&a[3].run,Run::Effect(Effect::OpenUrl(u)) if u=="https://example.awsapps.com/start")
    );
}
#[test]
fn local_search_and_failed_refresh() {
    let t = Trial::new(settings());
    let mut v = t.open("environments");
    t.sync(Reply::Denied);
    assert!(v.poll());
    assert_eq!(rows(&*v)[0].title, Error::AccessDenied.message());
    actions(rows(&*v)[0], &["Retry Sync", "Open Settings"]);
    t.sync(Reply::Ready);
    assert!(v.poll());
    let calls = t.fake.calls.load(Relaxed);
    check_actions(
        t.root()
            .iter()
            .find(|i| i.title == "Production (Role0)")
            .unwrap(),
    );
    for (q, n) in [
        ("  pRdCtN  ", 2),
        ("000000000001", 2),
        ("role1", 2),
        ("xyz", 0),
    ] {
        v.set_query(q);
        assert_eq!(rows(&*v).len(), n, "{q}");
    }
    v.set_query("Production");
    check_actions(rows(&*v)[0]);
    assert_eq!(t.fake.calls.load(Relaxed), calls);
    v.set_query("");
    t.sync(Reply::Unauthorized);
    assert!(v.poll());
    let items = rows(&*v);
    assert_eq!(items.len(), 5);
    assert!(items[0].title.contains(&Error::Unauthorized.message()));
    actions(items[0], &["Retry Sync", "Open Settings"]);
    assert_eq!(
        items
            .iter()
            .filter(|i| i.key.as_str().starts_with("env/"))
            .count(),
        4
    );
}
#[test]
fn cross_field_search() {
    let t = Trial::new(settings());
    t.sync(Reply::Ready);
    let mut snapshot = (*t.aws.0.snapshot()).clone();
    let envs = &mut snapshot.catalog.as_mut().unwrap().environments;
    envs.truncate(2);
    envs[0].account_name = "Staging".into();
    envs[0].role_name = "PowerUser".into();
    envs[0].multi_role = false;
    envs[1].account_id = "222222222222".into();
    envs[1].multi_role = false;
    let mut v = view::Environments::new(Aws::with_snapshot(settings(), snapshot).0, String::new());
    for (q, title) in [
        ("staging power", "Staging"),
        ("production 2222", "Production"),
    ] {
        v.set_query(q);
        assert_eq!(rows(&v).len(), 1);
        assert_eq!(rows(&v)[0].title, title);
    }
}
#[test]
fn cache_write_failure() {
    let t = Trial::new(settings());
    t.sync(Reply::Ready);
    let before = t.aws.0.snapshot();
    let version = t.registry.catalog_version();
    let cache = t.host.cache_dir().join("catalog.json");
    std::fs::remove_file(&cache).unwrap();
    std::fs::create_dir(cache).unwrap();
    t.now.fetch_add(1, Relaxed);
    t.queue.effects.lock().unwrap().clear();
    t.sync(Reply::Ready);
    let after = t.aws.0.snapshot();
    assert_eq!(after.phase, SyncPhase::Failed(Error::CacheWrite));
    assert_eq!(before.catalog, after.catalog);
    assert_eq!(version, t.registry.catalog_version());
    assert!(matches!(
        t.queue.effects.lock().unwrap().as_slice(),
        [Effect::OpenUrl(_)]
    ));
}
#[test]
fn late_cache_preserves_failure() {
    let mut t = Trial::new(settings());
    t.sync(Reply::Ready);
    let catalog = t.aws.0.snapshot().catalog.clone();
    let aws = plugin(settings(), t.fake.clone(), t.now.clone());
    t.registry.replace(aws.clone()).unwrap();
    t.aws = aws;
    t.host = t.registry.host(PluginId("aws"));
    t.sync(Reply::Denied);
    t.queue.latest();
    assert_eq!(t.aws.0.snapshot().catalog, catalog);
    assert_eq!(
        t.aws.0.snapshot().phase,
        SyncPhase::Failed(Error::AccessDenied)
    );
    assert!(
        rows(&*t.open("environments"))[0]
            .title
            .starts_with("Couldn't sync: ")
    );
}
