use crate::{Error, Provider, Settings, Snapshot};
use sigil_core::{Host, write_atomic};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) enum State {
    NoToken,
    Loading,
    Ready {
        snapshot: Arc<Snapshot>,
        error: Option<Error>,
    },
    Failed(Error),
}

struct Catalog {
    state: Arc<State>,
    running: bool,
}

// The replacement's startup worker may run before the old instance's last
// write. Share both the list and its writer lock while either is alive.
struct Recent {
    path: PathBuf,
    names: Mutex<Arc<Vec<String>>>,
    disk: Mutex<()>,
}

impl Recent {
    fn load(path: PathBuf) -> Arc<Self> {
        static LISTS: LazyLock<Mutex<HashMap<PathBuf, Weak<Recent>>>> =
            LazyLock::new(Mutex::default);
        let mut lists = LISTS.lock().unwrap();
        lists.retain(|_, list| list.strong_count() != 0);
        if let Some(list) = lists.get(&path).and_then(Weak::upgrade) {
            return list;
        }
        let mut names = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
            .unwrap_or_default();
        names.truncate(50);
        let list = Arc::new(Self {
            path,
            names: Mutex::new(Arc::new(names)),
            disk: Mutex::default(),
        });
        lists.insert(list.path.clone(), Arc::downgrade(&list));
        list
    }
    fn save(&self) {
        let _guard = self.disk.lock().unwrap();
        let names = self.names.lock().unwrap().clone();
        if let Ok(bytes) = serde_json::to_vec(names.as_ref())
            && let Err(error) = write_atomic(&self.path, &bytes)
        {
            eprintln!("GitHub: couldn't write recent.json: {error}");
        }
    }
}

pub(crate) struct Sync {
    provider: Arc<dyn Provider>,
    orgs: Vec<String>,
    interval: Duration,
    catalog: Mutex<Catalog>,
    recent: OnceLock<Arc<Recent>>,
    disk: Mutex<()>,
    stopped: AtomicBool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Sync {
    pub fn new(settings: &Settings, provider: Arc<dyn Provider>, enabled: bool) -> Self {
        let state = if enabled {
            State::Loading
        } else {
            State::NoToken
        };
        Self {
            provider,
            orgs: settings.orgs.clone(),
            interval: Duration::from_secs(settings.refresh_minutes * 60),
            catalog: Mutex::new(Catalog {
                state: Arc::new(state),
                running: false,
            }),
            recent: OnceLock::new(),
            disk: Mutex::default(),
            stopped: AtomicBool::new(false),
        }
    }

    pub fn state(&self) -> Arc<State> {
        self.catalog.lock().unwrap().state.clone()
    }
    pub fn recent(&self) -> Arc<Vec<String>> {
        static EMPTY: LazyLock<Arc<Vec<String>>> = LazyLock::new(Arc::default);
        self.recent
            .get()
            .map_or_else(|| EMPTY.clone(), |list| list.names.lock().unwrap().clone())
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        // Wait for a writer that already passed its stop check.
        drop(self.disk.lock().unwrap());
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn start(self: &Arc<Self>, host: &Host) {
        // The shell may still be fetching the keychain token. Leave the cache
        // untouched until an authenticated refresh can run.
        self.enqueue(host, Duration::ZERO, true);
    }

    fn remove_catalog(&self, host: &Host) {
        let _guard = self.disk.lock().unwrap();
        if !self.stopped()
            && let Err(error) = fs::remove_file(host.cache_dir().join("catalog.json"))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("GitHub: couldn't remove catalog.json: {error}");
        }
    }

    fn schedule(self: &Arc<Self>, host: &Host) {
        if self.stopped() {
            return;
        }
        let weak = Arc::downgrade(self);
        let worker = host.clone();
        host.spawn_after(self.interval, move || {
            if let Some(sync) = weak.upgrade() {
                sync.refresh(&worker, Duration::ZERO);
                sync.schedule(&worker);
            }
        });
    }

    pub fn refresh(self: &Arc<Self>, host: &Host, max_age: Duration) {
        self.enqueue(host, max_age, false);
    }

    fn enqueue(self: &Arc<Self>, host: &Host, max_age: Duration, startup: bool) {
        {
            let mut catalog = self.catalog.lock().unwrap();
            if self.stopped() || catalog.running || matches!(catalog.state.as_ref(), State::NoToken)
            {
                return;
            }
            if !max_age.is_zero()
                && let State::Ready { snapshot, .. } = catalog.state.as_ref()
                && now().saturating_sub(snapshot.fetched_at) <= max_age.as_secs()
            {
                return;
            }
            catalog.running = true;
            if matches!(catalog.state.as_ref(), State::Failed(_)) {
                catalog.state = Arc::new(State::Loading);
            }
        }
        let sync = self.clone();
        let worker = host.clone();
        host.spawn(move || {
            if sync.stopped() {
                return;
            }
            if startup {
                sync.load(&worker);
                sync.schedule(&worker);
            }
            let mut viewer = None;
            let result = sync.fetch(&mut viewer);
            if sync.stopped() {
                return;
            }
            let discard = matches!(result, Err(Error::Unauthorized))
                || (result.is_err()
                    && matches!(
                        (viewer, sync.state().as_ref()),
                        (Some(login), State::Ready { snapshot, .. }) if login != snapshot.login
                    ));
            if discard {
                sync.remove_catalog(&worker);
            } else if let Ok(snapshot) = &result
                && let Ok(bytes) = serde_json::to_vec(snapshot)
            {
                let _guard = sync.disk.lock().unwrap();
                if sync.stopped() {
                    return;
                }
                if let Err(error) = write_atomic(&worker.cache_dir().join("catalog.json"), &bytes) {
                    eprintln!("GitHub: couldn't write catalog.json: {error}");
                }
            }
            let mut catalog = sync.catalog.lock().unwrap();
            catalog.state = Arc::new(match result {
                Err(e) if discard => State::Failed(e),
                Ok(snapshot) => State::Ready {
                    snapshot: Arc::new(snapshot),
                    error: None,
                },
                Err(e) => match catalog.state.as_ref() {
                    State::Ready { snapshot, .. } => State::Ready {
                        snapshot: snapshot.clone(),
                        error: Some(e),
                    },
                    _ => State::Failed(e),
                },
            });
            catalog.running = false;
            drop(catalog);
            worker.wake();
        });
    }

    fn load(&self, host: &Host) {
        self.recent
            .get_or_init(|| Recent::load(host.data_dir().join("recent.json")));
        if let Ok(data) = fs::read(host.cache_dir().join("catalog.json"))
            && let Ok(snapshot) = serde_json::from_slice::<Snapshot>(&data)
            && snapshot.version == 1
            && !self.stopped()
        {
            self.catalog.lock().unwrap().state = Arc::new(State::Ready {
                snapshot: Arc::new(snapshot),
                error: None,
            });
            host.wake();
        }
    }

    fn fetch(&self, viewer: &mut Option<String>) -> Result<Snapshot, Error> {
        // Cancellation discards the result in enqueue, including this local error.
        let check = || {
            if self.stopped() {
                Err(Error::Network)
            } else {
                Ok(())
            }
        };
        check()?;
        let login = self.provider.viewer()?;
        *viewer = Some(login.clone());
        let mut repos = Vec::new();
        let mut names = HashSet::new();
        for org in std::iter::once(None).chain(self.orgs.iter().map(Some)) {
            let mut after = None;
            for _ in 0..50 {
                check()?;
                let page = match org {
                    None => self.provider.viewer_repos(after.as_deref())?,
                    Some(org) => self.provider.org_repos(org, after.as_deref())?,
                };
                repos.extend(
                    page.repos
                        .into_iter()
                        .filter(|repo| names.insert(repo.name_with_owner.clone())),
                );
                after = page.next;
                if after.is_none() {
                    break;
                }
            }
        }
        repos.sort_by(|a, b| b.pushed_at.cmp(&a.pushed_at));
        check()?;
        let mut prs = self.provider.pull_requests()?;
        let mut seen = HashSet::new();
        for group in [&mut prs.review_requested, &mut prs.mine, &mut prs.assigned] {
            group.retain(|pr| seen.insert((pr.repo.clone(), pr.number)));
        }
        Ok(Snapshot {
            version: 1,
            login,
            fetched_at: now(),
            repos,
            prs,
        })
    }

    pub fn record_open(self: &Arc<Self>, host: &Host, repo: &str) {
        if self.stopped() {
            return;
        }
        // Startup loads recents before exposing any repository items.
        let Some(list) = self.recent.get().cloned() else {
            return;
        };
        {
            let mut recent = list.names.lock().unwrap();
            let recent = Arc::make_mut(&mut recent);
            recent.retain(|name| name != repo);
            recent.insert(0, repo.into());
            recent.truncate(50);
        }
        host.spawn(move || list.save());
    }
}
