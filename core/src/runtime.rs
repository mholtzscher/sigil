use crate::*;
use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
pub(crate) const COMMAND_PREFIX: &str = "command/";

fn plugin_items(plugin: PluginId, mut items: Vec<Item>) -> Vec<Item> {
    items.retain(|item| {
        if item.key.as_str().starts_with(COMMAND_PREFIX) {
            if cfg!(debug_assertions) {
                eprintln!(
                    "plugin {plugin}: ignoring reserved key {}",
                    item.key.as_str()
                );
            }
            return false;
        }
        true
    });
    items
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Items(PluginId),
    Commands(PluginId),
}
type Slots = HashMap<Slot, Arc<[Arc<Item>]>>;
/// Copy-on-write catalogs shared by plugin hosts.
#[derive(Clone, Default)]
pub struct Catalogs {
    slots: Arc<RwLock<Arc<Slots>>>,
    version: Arc<AtomicU64>,
}
/// Immutable view of all slots.
#[derive(Clone, Default)]
pub struct CatalogSnapshot(Arc<Slots>);
impl CatalogSnapshot {
    pub(crate) fn items<'a>(
        &'a self,
        include: impl Fn(PluginId) -> bool + 'a,
    ) -> impl Iterator<Item = (PluginId, Arc<Item>)> + 'a {
        self.0
            .iter()
            .filter_map(move |(&slot, items)| {
                let (Slot::Items(id) | Slot::Commands(id)) = slot;
                include(id).then_some((id, items))
            })
            .flat_map(|(id, items)| items.iter().cloned().map(move |i| (id, i)))
    }
}
impl Catalogs {
    fn replace(&self, slot: Slot, items: Vec<Item>) {
        let items = items.into_iter().map(Arc::new).collect();
        let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
        Arc::make_mut(&mut slots).insert(slot, items);
        self.version.fetch_add(1, Ordering::Release);
    }
    /// Replace one dynamic slot from any thread, preserving registry commands.
    pub fn publish(&self, id: PluginId, items: Vec<Item>) {
        self.replace(Slot::Items(id), plugin_items(id, items))
    }
    /// Retain the current slots for a worker without copying their items.
    pub fn snapshot(&self) -> CatalogSnapshot {
        CatalogSnapshot(self.slots.read().unwrap_or_else(|e| e.into_inner()).clone())
    }
    /// Read the publication counter from any thread.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }
}
// Retirement flips the flag while holding only the route lock, then waits for
// any publication or effect already underway after releasing that lock.
struct HostState {
    active: AtomicBool,
    writes: Mutex<()>,
}
impl HostState {
    fn new() -> Self {
        Self {
            active: AtomicBool::new(true),
            writes: Mutex::new(()),
        }
    }
    fn live(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
}

/// Shell services scoped to one plugin.
#[derive(Clone)]
pub struct Host {
    plugin: PluginId,
    state: Arc<HostState>,
    catalogs: Catalogs,
    services: Arc<dyn Services>,
}
impl Host {
    /// Return the plugin namespace bound to this host.
    pub fn plugin(&self) -> PluginId {
        self.plugin
    }
    /// Whether this host still belongs to a live plugin. Retired hosts ignore
    /// new work, publications, effects and wake requests.
    pub fn is_active(&self) -> bool {
        self.state.live()
    }

    /// Replace only this plugin’s catalog from any thread and wake the UI. Registry-owned `command/` keys are discarded.
    /// Hosts retained after plugin replacement can no longer publish.
    pub fn publish(&self, items: Vec<Item>) {
        // Validate and publish under the same guard so replacement cannot
        // clear the slot between a successful check and the actual write.
        let write = self.state.writes.lock().unwrap_or_else(|e| e.into_inner());
        if !self.is_active() {
            return;
        }
        self.catalogs.publish(self.plugin, items);
        drop(write);
        self.wake()
    }
    /// Transfer work to a background worker from any thread.
    pub fn spawn(&self, f: impl FnOnce() + Send + 'static) {
        if self.is_active() {
            self.services.spawn(Box::new(f))
        }
    }
    /// Schedule a job from any thread to run once off the UI thread after `delay`.
    pub fn spawn_after(&self, delay: std::time::Duration, job: impl FnOnce() + Send + 'static) {
        if self.is_active() {
            self.services.spawn_after(delay, Box::new(job));
        }
    }
    /// Request a UI poll from any thread.
    pub fn wake(&self) {
        if self.is_active() {
            self.services.wake()
        }
    }
    /// Send this plugin's effects from any thread. The shell executes them on
    /// the UI thread with the normal dismissal policy. Retired hosts discard effects.
    pub fn emit(&self, effects: Vec<Effect>) {
        let _write = self.state.writes.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_active() {
            self.services.emit(self.plugin, effects);
        }
    }
    /// Request clipboard text. `None` means no text is available.
    /// The reply may run on any thread; never assume it runs on the UI thread.
    pub fn read_clipboard_text(&self, reply: impl FnOnce(Option<String>) + Send + 'static) {
        if !self.is_active() {
            return;
        }
        let state = self.state.clone();
        self.services.read_clipboard_text(Box::new(move |text| {
            if state.live() {
                reply(text);
            }
        }));
    }
    /// Create an independent worker result slot. Superseded and dropped results are discarded.
    pub fn latest<T: Send + 'static>(&self) -> Latest<T> {
        Latest {
            host: self.clone(),
            state: Arc::new(Mutex::new((0, None))),
        }
    }
    fn directory(&self, root: PathBuf) -> PathBuf {
        let path = root.join(self.plugin.0);
        let _ = std::fs::create_dir_all(&path);
        path
    }
    /// Return this plugin’s data directory, attempting creation synchronously; prefer a worker.
    pub fn data_dir(&self) -> PathBuf {
        self.directory(self.services.data_dir())
    }
    /// Return this plugin’s cache directory, attempting creation synchronously; prefer a worker.
    pub fn cache_dir(&self) -> PathBuf {
        self.directory(self.services.cache_dir())
    }
}
/// Only the newest generation may deliver a result.
pub struct Latest<T> {
    host: Host,
    state: Arc<Mutex<(u64, Option<T>)>>,
}
impl<T> Latest<T> {
    fn invalidate(&self) -> u64 {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let generation = state.0.wrapping_add(1);
        let old = state.1.take();
        state.0 = generation;
        drop(state);
        drop(old);
        generation
    }
    /// Discard pending and future results of prior requests from any thread. Running jobs may finish.
    pub fn cancel(&self) {
        self.invalidate();
    }
    /// Collect the newest completed result once on the UI thread without waiting for the job.
    pub fn take(&self) -> Option<T> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .take()
    }
}
impl<T: Send + 'static> Latest<T> {
    /// Run work off the UI thread and wake the UI on delivery. New requests, cancellation and drop invalidate earlier results.
    pub fn request(&self, f: impl FnOnce() -> T + Send + 'static) {
        let generation = self.invalidate();
        let weak = Arc::downgrade(&self.state);
        let services = Arc::downgrade(&self.host.services);
        let host_state = self.host.state.clone();
        self.host.spawn(move || {
            let Some(state) = weak.upgrade() else { return };
            if state.lock().unwrap_or_else(|e| e.into_inner()).0 != generation {
                return;
            }
            let result = f();
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.0 != generation {
                return;
            }
            guard.1 = Some(result);
            drop(guard);
            if host_state.live()
                && let Some(s) = services.upgrade()
            {
                s.wake()
            }
        })
    }
}
impl<T> Drop for Latest<T> {
    fn drop(&mut self) {
        self.cancel()
    }
}
/// Two manifests claimed the same namespace.
#[derive(Debug)]
pub struct RegistryError(PluginId);
impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "duplicate plugin id: {}", self.0)
    }
}
impl std::error::Error for RegistryError {}
struct Instance {
    // A read guard admits one callback. Retirement waits for admitted calls
    // without holding the routing lock, then releases the guard before stop().
    retired: RwLock<bool>,
    plugin: Arc<dyn Plugin>,
    manifest: Manifest,
    state: Arc<HostState>,
}

impl Instance {
    fn new(plugin: Arc<dyn Plugin>) -> Self {
        Self {
            retired: RwLock::new(false),
            manifest: plugin.manifest(),
            plugin,
            state: Arc::new(HostState::new()),
        }
    }

    fn deactivate(&self) {
        self.state.active.store(false, Ordering::Release);
    }

    fn stop(&self) {
        *self.retired.write().unwrap_or_else(|e| e.into_inner()) = true;
        drop(self.state.writes.lock().unwrap_or_else(|e| e.into_inner()));
        self.plugin.stop();
    }

    fn commands(&self) -> Vec<Item> {
        let id = self.manifest.id;
        self.manifest
            .commands
            .iter()
            .map(|c| {
                let command = CommandRef {
                    plugin: id,
                    command: c.id,
                };
                let mut item = Item::new(
                    format!("{COMMAND_PREFIX}{}", c.id.0),
                    c.title,
                    Action::new("Open", Effect::OpenCommand(command)),
                )
                .icon(c.icon.clone());
                for &keyword in &c.keywords {
                    item = item.keyword(keyword);
                }
                item
            })
            .collect()
    }
}

// Only the short transition and enqueue operations hold this lock. In particular,
// neither stop/start nor a plugin callback runs under it.
struct Registration {
    id: PluginId,
    route: Mutex<Route>,
    lifecycle: Mutex<()>,
}

struct Route {
    current: Arc<Instance>,
    generation: u64,
    phase: Phase,
}

enum Phase {
    Cold,
    Applying {
        subscriptions: Vec<Topic>,
        queue: Vec<Event>,
    },
    Ready,
}

impl Registration {
    fn route(&self) -> std::sync::MutexGuard<'_, Route> {
        self.route.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Result of opening a command through the registry.
pub struct Opened {
    /// The bound view or effects returned by the registry.
    pub outcome: Outcome,
    /// Generation captured with the selected route, or None for an unknown plugin.
    pub generation: Option<u64>,
}

fn applying() -> Outcome {
    Outcome::Done(vec![Effect::Hud("Applying settings — try again".into())])
}

fn subscribed(subscriptions: &[Topic], event: &Event) -> bool {
    let topic = match event {
        Event::ClipboardChanged(_) => Topic::Clipboard,
        Event::PanelShown => Topic::PanelShown,
    };
    subscriptions.contains(&topic)
}

/// Stable plugin registration order and shared searchable data.
pub struct Registry {
    plugins: Vec<Registration>,
    catalogs: Catalogs,
    services: Arc<dyn Services>,
}
impl Registry {
    /// Take ownership of plugin handles and collect manifests synchronously, rejecting duplicate IDs.
    pub fn new(
        plugins: Vec<Arc<dyn Plugin>>,
        services: Arc<dyn Services>,
    ) -> Result<Self, RegistryError> {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for plugin in plugins {
            let current = Arc::new(Instance::new(plugin));
            let id = current.manifest.id;
            if !seen.insert(id) {
                return Err(RegistryError(id));
            }
            entries.push(Registration {
                id,
                lifecycle: Mutex::new(()),
                route: Mutex::new(Route {
                    current,
                    generation: 0,
                    phase: Phase::Cold,
                }),
            });
        }
        Ok(Self {
            plugins: entries,
            catalogs: Catalogs::default(),
            services,
        })
    }

    fn find(&self, id: PluginId) -> Option<&Registration> {
        self.plugins.iter().find(|p| p.id == id)
    }

    /// Start each plugin once. No callbacks are routed until startup completes.
    pub fn start(&self) {
        for slot in &self.plugins {
            let _guard = slot.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
            let entry = {
                let mut route = slot.route();
                if !matches!(route.phase, Phase::Cold) {
                    continue;
                }
                route.phase = Phase::Applying {
                    subscriptions: route.current.manifest.subscriptions.clone(),
                    queue: vec![],
                };
                route.current.clone()
            };
            self.start_instance(slot, entry, false);
        }
    }

    /// Run on a worker. The old host is disabled before waiting for any in-flight
    /// callbacks. Actions return a retry HUD and events queue through startup.
    pub fn replace(&self, plugin: Arc<dyn Plugin>) -> Result<(), String> {
        let next = Arc::new(Instance::new(plugin));
        let id = next.manifest.id;
        let slot = self
            .find(id)
            .ok_or_else(|| format!("Unknown plugin: {id}"))?;
        let _guard = slot.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        let (old, started) = {
            let mut route = slot.route();
            let started = matches!(route.phase, Phase::Ready);
            route.current.deactivate();
            route.phase = Phase::Applying {
                subscriptions: next.manifest.subscriptions.clone(),
                queue: vec![],
            };
            (route.current.clone(), started)
        };
        if started {
            old.stop();
        }
        self.catalogs.replace(Slot::Items(id), Vec::new());
        self.start_instance(slot, next, true);
        Ok(())
    }

    fn start_instance(&self, slot: &Registration, next: Arc<Instance>, replacement: bool) {
        let host = self.instance_host(&next);
        next.plugin.start(host.clone());
        // Drain batches outside the lock. Events arriving during replay join
        // the next batch and cannot overtake an earlier event.
        loop {
            let events = {
                let mut route = slot.route();
                let Phase::Applying { queue, .. } = &mut route.phase else {
                    unreachable!()
                };
                if queue.is_empty() {
                    if replacement || !next.manifest.commands.is_empty() {
                        self.catalogs
                            .replace(Slot::Commands(slot.id), next.commands());
                    }
                    route.current = next.clone();
                    route.generation += u64::from(replacement);
                    route.phase = Phase::Ready;
                    break;
                }
                std::mem::take(queue)
            };
            for event in events {
                next.plugin.on_event(&event, &host);
            }
        }
        if replacement || !next.manifest.commands.is_empty() {
            self.services.wake();
        }
    }

    /// Completed replacements for this plugin, initially zero. On wake, compare
    /// with [`Opened::generation`] to detect stale views.
    pub fn replacement_generation(&self, plugin: PluginId) -> Option<u64> {
        self.find(plugin).map(|slot| slot.route().generation)
    }

    fn instance_host(&self, entry: &Instance) -> Host {
        Host {
            plugin: entry.manifest.id,
            state: entry.state.clone(),
            catalogs: self.catalogs.clone(),
            services: self.services.clone(),
        }
    }

    /// Create a thread-safe host bound to the current instance of this plugin.
    pub fn host(&self, plugin: PluginId) -> Host {
        if let Some(slot) = self.find(plugin) {
            return self.instance_host(&slot.route().current);
        }
        Host {
            plugin,
            state: Arc::new(HostState::new()),
            catalogs: self.catalogs.clone(),
            services: self.services.clone(),
        }
    }

    /// Clone the registered manifests in startup order without calling plugins.
    pub fn manifests(&self) -> Vec<Manifest> {
        self.plugins
            .iter()
            .map(|slot| slot.route().current.manifest.clone())
            .collect()
    }
    /// Read the catalog revision on the UI thread to detect background publications.
    pub fn catalog_version(&self) -> u64 {
        self.catalogs.version()
    }

    /// Capture the current catalog. Run the returned job off the UI thread to gather suggestions and rank results.
    /// Contributions from instances retired since capture are discarded.
    pub fn search_job(
        &self,
        q: Query,
        frecency: FrecencySnapshot,
        limit: usize,
    ) -> impl FnOnce() -> Vec<Hit> + Send + 'static {
        self.search_job_shared(q, Arc::new(frecency), limit)
    }

    /// Capture a search job sharing the same usage scores across queries.
    pub fn search_job_shared(
        &self,
        q: Query,
        frecency: Arc<FrecencySnapshot>,
        limit: usize,
    ) -> impl FnOnce() -> Vec<Hit> + Send + 'static {
        let mut excluded = HashSet::new();
        let mut plugins = Vec::new();
        for slot in &self.plugins {
            let route = slot.route();
            if matches!(route.phase, Phase::Ready) {
                plugins.push(route.current.clone());
            } else {
                excluded.insert(slot.id);
            }
        }
        let snapshot = self.catalogs.snapshot();
        move || {
            let mut suggestions = Vec::new();
            for entry in &plugins {
                let retired = entry.retired.read().unwrap_or_else(|e| e.into_inner());
                if !*retired && entry.state.live() {
                    let id = entry.manifest.id;
                    suggestions.push((id, plugin_items(id, entry.plugin.suggest(&q))));
                }
            }

            // A later provider may have outlived an earlier one. Hold the final
            // retirement decisions stable until the limit has been applied.
            let guards: Vec<_> = plugins
                .iter()
                .map(|p| p.retired.read().unwrap_or_else(|e| e.into_inner()))
                .collect();
            excluded.extend(plugins.iter().zip(&guards).filter_map(|(p, retired)| {
                (**retired || !p.state.live()).then_some(p.manifest.id)
            }));
            suggestions.retain(|(id, _)| !excluded.contains(id));
            let items = snapshot.items(|id| !excluded.contains(&id));
            crate::search::rank(items, suggestions, &q, &frecency, limit)
        }
    }

    // Acquire the callback guard before releasing the routing lock, so a
    // replacement cannot stop this instance between lookup and invocation.
    fn action(&self, id: PluginId, run: impl FnOnce(&dyn Plugin, &Host) -> Outcome) -> Opened {
        let Some(slot) = self.find(id) else {
            return Opened {
                outcome: Outcome::Done(vec![]),
                generation: None,
            };
        };
        let route = slot.route();
        let generation = Some(route.generation);
        if !matches!(route.phase, Phase::Ready) {
            return Opened {
                outcome: applying(),
                generation,
            };
        }
        let entry = route.current.clone();
        let _guard = entry.retired.read().unwrap_or_else(|e| e.into_inner());
        drop(route);
        let host = self.instance_host(&entry);
        let outcome = run(entry.plugin.as_ref(), &host);
        Opened {
            outcome: BoundView::bind(outcome, &entry, &host),
            generation,
        }
    }

    /// Route the payload to a started plugin, or return a retry HUD during replacement.
    pub fn perform(&self, item: &ItemRef, p: Payload) -> Outcome {
        self.action(item.plugin, |plugin, host| plugin.perform(p, host))
            .outcome
    }

    /// Route the payload and inline values, or return a retry HUD during replacement.
    pub fn perform_with_args(&self, item: &ItemRef, p: Payload, args: Vec<String>) -> Outcome {
        self.action(item.plugin, |plugin, host| {
            plugin.perform_with_args(p, args, host)
        })
        .outcome
    }

    /// Return a bound view, a retry HUD during replacement, or no effects for an unknown command.
    /// The generation and plugin instance are selected under the same route lock.
    pub fn open(&self, cmd: &CommandRef) -> Opened {
        self.open_with_query(cmd, &Query::new(""))
    }

    /// Open with `query` from explicit activation. See [`Plugin::open_with_query`].
    pub fn open_with_query(&self, cmd: &CommandRef, query: &Query) -> Opened {
        self.action(cmd.plugin, |plugin, host| {
            plugin
                .open_with_query(&cmd.command, host.clone(), query)
                .map_or_else(|| Outcome::Done(vec![]), Outcome::Push)
        })
    }

    /// Deliver to started subscribers. While a plugin is changing, queue events
    /// for replay on the replacement worker after the new instance starts.
    pub fn dispatch(&self, ev: &Event) {
        for slot in &self.plugins {
            let mut route = slot.route();
            match &mut route.phase {
                Phase::Cold => continue,
                Phase::Applying {
                    queue,
                    subscriptions,
                } => {
                    if subscribed(subscriptions, ev) {
                        queue.push(ev.clone());
                    }
                    continue;
                }
                Phase::Ready => {}
            }
            let entry = route.current.clone();
            if subscribed(&entry.manifest.subscriptions, ev) {
                let _guard = entry.retired.read().unwrap_or_else(|e| e.into_inner());
                drop(route);
                entry.plugin.on_event(ev, &self.instance_host(&entry));
            }
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        for slot in &self.plugins {
            let route = slot.route();
            let entry = route.current.clone();
            let started = matches!(route.phase, Phase::Ready);
            drop(route);
            entry.deactivate();
            if started {
                entry.stop();
            }
        }
    }
}

mod bound_view;
use bound_view::BoundView;
