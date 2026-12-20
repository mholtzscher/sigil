use crate::{
    CATALOG_VERSION, Catalog, ClientRegistration, Environment, Error, PortalConfig, Provider,
    Settings, TokenPoll, build_environments,
};
use sigil_core::{Action, Clip, Effect, Host, Icon, Item, Shortcut, write_atomic};
use std::{
    collections::HashSet,
    fs,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthProgress {
    pub user_code: String,
    pub verification_uri_complete: String,
    pub expires_at_unix: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncPhase {
    Unconfigured,
    Idle,
    Starting,
    WaitingForBrowser(AuthProgress),
    Fetching,
    Failed(Error),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncSnapshot {
    pub phase: SyncPhase,
    pub catalog: Option<Catalog>,
}
struct State {
    snapshot: Arc<SyncSnapshot>,
    sync_id: u64,
    active: Option<u64>,
}
struct Poll {
    id: u64,
    client: ClientRegistration,
    device_code: String,
    deadline: i64,
    interval: u64,
}
pub(crate) type Clock = Arc<dyn Fn() -> i64 + Send + std::marker::Sync>;
pub(crate) struct Sync {
    pub portal: Option<PortalConfig>,
    provider: Arc<dyn Provider>,
    state: Mutex<State>,
    disk: Mutex<()>,
    stopped: AtomicBool,
    pub now: Clock,
    pub retry_backoff: Duration,
}
impl Sync {
    pub fn new(settings: Settings, provider: Arc<dyn Provider>) -> Self {
        let portal = settings.portal();
        let phase = if portal.is_some() {
            SyncPhase::Idle
        } else {
            SyncPhase::Unconfigured
        };
        Self {
            portal,
            provider,
            state: Mutex::new(State {
                snapshot: Arc::new(SyncSnapshot {
                    phase,
                    catalog: None,
                }),
                sync_id: 0,
                active: None,
            }),
            disk: Mutex::default(),
            stopped: AtomicBool::new(false),
            now: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64
            }),
            retry_backoff: Duration::ZERO,
        }
    }
    pub fn fixture(&mut self, snapshot: SyncSnapshot) {
        self.state.get_mut().unwrap().snapshot = Arc::new(snapshot);
        // Scenes must never load the user's cache or initiate sign-in.
        *self.stopped.get_mut() = true;
    }
    pub fn snapshot(&self) -> Arc<SyncSnapshot> {
        self.state.lock().unwrap().snapshot.clone()
    }
    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
    fn active(&self, id: u64) -> Option<MutexGuard<'_, State>> {
        let state = self.state.lock().unwrap();
        (!self.stopped() && state.active == Some(id)).then_some(state)
    }
    fn is_active(&self, id: u64) -> bool {
        self.active(id).is_some()
    }

    pub fn start(self: &Arc<Self>, host: Host) {
        if self.portal.is_none() || self.stopped() {
            return;
        }
        let sync = self.clone();
        host.clone().spawn(move || {
            let portal = sync.portal.as_ref().unwrap();
            if let Ok(bytes) = fs::read(host.cache_dir().join("catalog.json"))
                && let Ok(catalog) = serde_json::from_slice::<Catalog>(&bytes)
                && catalog.version == CATALOG_VERSION
                && catalog.start_url == portal.start_url
                && catalog.region == portal.region
            {
                // Serialize publication with a successful sync, even if startup ran late.
                let _disk = sync.disk.lock().unwrap();
                let mut state = sync.state.lock().unwrap();
                if sync.stopped() || state.snapshot.catalog.is_some() {
                    return;
                }
                let snapshot = Arc::make_mut(&mut state.snapshot);
                snapshot.catalog = Some(catalog);
                let snapshot = state.snapshot.clone();
                drop(state);
                publish_catalog(&host, portal, snapshot.catalog.as_ref().unwrap());
            }
        });
    }

    pub fn start_sync(self: &Arc<Self>, host: Host) {
        let mut state = self.state.lock().unwrap();
        if self.portal.is_none() || self.stopped() || state.active.is_some() {
            return;
        }
        state.sync_id += 1;
        let id = state.sync_id;
        state.active = Some(id);
        let snapshot = Arc::make_mut(&mut state.snapshot);
        snapshot.phase = SyncPhase::Starting;
        drop(state);
        host.wake();
        let sync = self.clone();
        host.clone().spawn(move || {
            if let Err(err) = sync.authorize(id, &host) {
                sync.fail(id, err, &host)
            }
        });
    }

    fn authorize(self: &Arc<Self>, id: u64, host: &Host) -> Result<(), Error> {
        if !self.is_active(id) {
            return Ok(());
        }
        let portal = self.portal.as_ref().unwrap();
        let client = self.provider.register_client(&portal.region)?;
        if !self.is_active(id) {
            return Ok(());
        }
        let auth =
            self.provider
                .start_device_authorization(&portal.region, &client, &portal.start_url)?;
        let Some(mut state) = self.active(id) else {
            return Ok(());
        };
        let ttl = auth.expires_in_secs.min(600);
        if ttl == 0 {
            return Err(Error::ExpiredToken);
        }
        let deadline = (self.now)().saturating_add(ttl as i64);
        Arc::make_mut(&mut state.snapshot).phase = SyncPhase::WaitingForBrowser(AuthProgress {
            user_code: auth.user_code,
            verification_uri_complete: auth.verification_uri_complete.clone(),
            expires_at_unix: deadline,
        });
        drop(state);
        host.wake();
        if self.is_active(id) {
            host.emit(vec![Effect::OpenUrl(auth.verification_uri_complete)]);
            self.schedule(
                host,
                Poll {
                    id,
                    client,
                    device_code: auth.device_code,
                    deadline,
                    interval: auth.interval_secs.max(1).min(ttl),
                },
            );
        }
        Ok(())
    }

    fn schedule(self: &Arc<Self>, host: &Host, poll: Poll) {
        let sync = Arc::downgrade(self);
        let worker = host.clone();
        let id = poll.id;
        host.spawn_after(Duration::from_secs(poll.interval), move || {
            if let Some(sync) = sync.upgrade()
                && let Err(err) = sync.poll(&worker, poll)
            {
                sync.fail(id, err, &worker)
            }
        });
    }

    fn poll(self: &Arc<Self>, host: &Host, mut poll: Poll) -> Result<(), Error> {
        let id = poll.id;
        if !self.is_active(id) {
            return Ok(());
        }
        if (self.now)() >= poll.deadline {
            return Err(Error::ExpiredToken);
        }
        let portal = self.portal.as_ref().unwrap();
        match self
            .provider
            .poll_token(&portal.region, &poll.client, &poll.device_code)?
        {
            TokenPoll::Pending => {}
            TokenPoll::SlowDown => poll.interval = poll.interval.saturating_add(5),
            TokenPoll::Ready { access_token } => {
                drop(poll);
                let Some(mut state) = self.active(id) else {
                    return Ok(());
                };
                Arc::make_mut(&mut state.snapshot).phase = SyncPhase::Fetching;
                drop(state);
                host.wake();
                let catalog = self.fetch(id, portal, &access_token)?;
                drop(access_token);
                self.finish(id, host, portal, catalog);
                return Ok(());
            }
        }
        if poll.interval > poll.deadline.saturating_sub((self.now)()).max(0) as u64 {
            return Err(Error::ExpiredToken);
        }
        if self.is_active(id) {
            self.schedule(host, poll)
        }
        Ok(())
    }

    fn pages<T>(
        &self,
        id: u64,
        limit: usize,
        request: impl Fn(Option<&str>) -> Result<(Vec<T>, Option<String>), Error>,
    ) -> Result<Vec<T>, Error> {
        let mut seen = HashSet::new();
        let mut next = None;
        let mut rows = Vec::new();
        for _ in 0..limit {
            let mut retries = 0;
            let (page, token) = loop {
                // fail() ignores this local error once the job is cancelled.
                if !self.is_active(id) {
                    return Err(Error::AccessDenied);
                }
                match request(next.as_deref()) {
                    Err(Error::RateLimited) if retries < 2 && self.is_active(id) => {
                        retries += 1;
                        if !self.retry_backoff.is_zero() {
                            std::thread::sleep(self.retry_backoff)
                        }
                    }
                    result => break result?,
                }
            };
            rows.extend(page);
            let Some(token) = token.filter(|t| !t.is_empty()) else {
                return Ok(rows);
            };
            if !seen.insert(token.clone()) {
                break;
            }
            next = Some(token);
        }
        Err(Error::Decode("Incomplete AWS response".into()))
    }

    fn fetch(&self, id: u64, portal: &PortalConfig, token: &str) -> Result<Catalog, Error> {
        let accounts = self.pages(id, 50, |next| {
            let page = self.provider.list_accounts(&portal.region, token, next)?;
            Ok((page.accounts, page.next_token))
        })?;
        let mut assignments = Vec::new();
        let mut seen = HashSet::new();
        for account in accounts {
            if !seen.insert(account.account_id.clone()) {
                continue;
            }
            let roles = self.pages(id, 20, |next| {
                let page = self.provider.list_account_roles(
                    &portal.region,
                    token,
                    &account.account_id,
                    next,
                )?;
                Ok((page.role_names, page.next_token))
            })?;
            assignments.push((account, roles));
        }
        Ok(Catalog {
            version: CATALOG_VERSION,
            start_url: portal.start_url.clone(),
            region: portal.region.clone(),
            synced_at_unix: (self.now)(),
            environments: build_environments(assignments),
        })
    }

    fn finish(&self, id: u64, host: &Host, portal: &PortalConfig, catalog: Catalog) {
        let count = catalog.environments.len();
        let bytes = serde_json::to_vec(&catalog).expect("catalog contains only JSON values");
        let _disk = self.disk.lock().unwrap();
        if !self.is_active(id) {
            return;
        }
        if write_atomic(&host.cache_dir().join("catalog.json"), &bytes).is_err() {
            drop(_disk);
            return self.fail(id, Error::CacheWrite, host);
        }
        // Cancellation takes disk before state, so the committed write still belongs to id.
        let mut state = self.state.lock().unwrap();
        state.active = None;
        let snapshot = Arc::new(SyncSnapshot {
            phase: SyncPhase::Idle,
            catalog: Some(catalog),
        });
        state.snapshot = snapshot.clone();
        drop(state);
        drop(_disk);
        publish_catalog(host, portal, snapshot.catalog.as_ref().unwrap());
        let noun = if count == 1 {
            "environment"
        } else {
            "environments"
        };
        host.emit(vec![Effect::Hud(format!("Synced {count} AWS {noun}"))]);
    }

    fn fail(&self, id: u64, err: Error, host: &Host) {
        let Some(mut state) = self.active(id) else {
            return;
        };
        state.active = None;
        let snapshot = Arc::make_mut(&mut state.snapshot);
        snapshot.phase = SyncPhase::Failed(err);
        drop(state);
        host.wake();
    }

    fn cancel(&self) -> bool {
        let _disk = self.disk.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        if state.active.take().is_none() {
            return false;
        }
        Arc::make_mut(&mut state.snapshot).phase = SyncPhase::Idle;
        true
    }
    pub fn cancel_sync(&self, host: &Host) {
        if self.cancel() {
            host.wake()
        }
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.cancel();
    }
}

fn publish_catalog(host: &Host, portal: &PortalConfig, catalog: &Catalog) {
    // Host::publish also wakes the UI.
    host.publish(
        catalog
            .environments
            .iter()
            .map(|env| environment_item(env, portal))
            .collect(),
    );
}

pub(crate) fn environment_item(env: &Environment, portal: &PortalConfig) -> Item {
    let url = env.console_url(&portal.start_url, portal.default_console_region.as_deref());
    Item::new(
        env.key(),
        env.title(),
        Action::new("Open Console", Effect::OpenUrl(url.clone())),
    )
    .subtitle(env.subtitle())
    .icon(Icon::Symbol("cloud"))
    .keyword(&env.account_name)
    .keyword(&env.role_name)
    .keyword(&env.account_id)
    .keyword("aws")
    .action(
        Action::new("Copy Console URL", Effect::Copy(Clip::text(url)))
            .shortcut(Shortcut("cmd+shift+c")),
    )
    .action(Action::new(
        "Copy Account ID",
        Effect::Copy(Clip::text(env.account_id.clone())),
    ))
    .action(Action::new(
        "Open AWS Start Page",
        Effect::OpenUrl(portal.start_url.clone()),
    ))
}
