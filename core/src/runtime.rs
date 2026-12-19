use crate::*;
use std::{
    collections::HashMap,
    fmt,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};
const COMMAND_PREFIX: &str = "command/";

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
    pub(crate) fn items(&self) -> impl Iterator<Item = (PluginId, Arc<Item>)> + '_ {
        self.0.iter().flat_map(|(&slot, items)| {
            let (Slot::Items(id) | Slot::Commands(id)) = slot;
            items.iter().cloned().map(move |i| (id, i))
        })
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
/// Shell services scoped to one plugin.
#[derive(Clone)]
pub struct Host {
    plugin: PluginId,
    active: Arc<Mutex<bool>>,
    catalogs: Catalogs,
    services: Arc<dyn Services>,
}
impl Host {
    /// Return the plugin namespace bound to this host.
    pub fn plugin(&self) -> PluginId {
        self.plugin
    }
    /// Replace only this plugin’s catalog from any thread and wake the UI. Registry-owned `command/` keys are discarded.
    /// Hosts retained after plugin replacement can no longer publish.
    pub fn publish(&self, items: Vec<Item>) {
        // Validate and publish under the same guard so replacement cannot
        // clear the slot between a successful check and the actual write.
        let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if !*active {
            return;
        }
        self.catalogs.publish(self.plugin, items);
        drop(active);
        self.wake()
    }
    /// Transfer work to a background worker from any thread.
    pub fn spawn(&self, f: impl FnOnce() + Send + 'static) {
        self.services.spawn(Box::new(f))
    }
    /// Schedule a job from any thread to run once off the UI thread after `delay`.
    pub fn spawn_after(&self, delay: std::time::Duration, job: impl FnOnce() + Send + 'static) {
        self.services.spawn_after(delay, Box::new(job));
    }
    /// Request a UI poll from any thread.
    pub fn wake(&self) {
        self.services.wake()
    }
    /// Send this plugin's effects from any thread. The shell executes them on
    /// the UI thread with the normal dismissal policy. Retired hosts discard effects.
    pub fn emit(&self, effects: Vec<Effect>) {
        let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active {
            self.services.emit(self.plugin, effects);
        }
    }
    /// Request clipboard text. `None` means no text is available.
    /// The reply may run on any thread; never assume it runs on the UI thread.
    pub fn read_clipboard_text(&self, reply: impl FnOnce(Option<String>) + Send + 'static) {
        self.services.read_clipboard_text(Box::new(reply));
    }
    /// Create an independent worker result slot. Superseded and dropped results are discarded.
    pub fn latest<T: Send + 'static>(&self) -> Latest<T> {
        Latest {
            services: self.services.clone(),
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
    services: Arc<dyn Services>,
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
        let services = Arc::downgrade(&self.services);
        self.services.spawn(Box::new(move || {
            let result = f();
            let Some(state) = weak.upgrade() else { return };
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.0 != generation {
                return;
            }
            guard.1 = Some(result);
            drop(guard);
            if let Some(s) = services.upgrade() {
                s.wake()
            }
        }))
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
    // Queued snapshots survive registry drop. Only replacement invalidates
    // their search data; either lifecycle event disables host side effects.
    replaced: RwLock<bool>,
    plugin: Arc<dyn Plugin>,
    manifest: Manifest,
    active: Arc<Mutex<bool>>,
}

impl Instance {
    fn new(plugin: Arc<dyn Plugin>) -> Self {
        Self {
            replaced: RwLock::new(false),
            manifest: plugin.manifest(),
            plugin,
            active: Arc::new(Mutex::new(true)),
        }
    }

    fn stop(&self) {
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = false;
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
                Item::new(
                    format!("{COMMAND_PREFIX}{}", c.id.0),
                    c.title,
                    Action::new("Open", Effect::OpenCommand(command)),
                )
                .icon(c.icon.clone())
            })
            .collect()
    }
}

/// Stable plugin registration order and shared searchable data.
pub struct Registry {
    plugins: RwLock<Vec<Arc<Instance>>>,
    lifecycle: Mutex<()>,
    catalogs: Catalogs,
    services: Arc<dyn Services>,
}
impl Registry {
    /// Take ownership of plugin handles and collect manifests synchronously, rejecting duplicate IDs.
    pub fn new(
        plugins: Vec<Arc<dyn Plugin>>,
        services: Arc<dyn Services>,
    ) -> Result<Self, RegistryError> {
        let mut seen = std::collections::HashSet::new();
        let mut entries = Vec::new();
        for plugin in plugins {
            let entry = Instance::new(plugin);
            if !seen.insert(entry.manifest.id) {
                return Err(RegistryError(entry.manifest.id));
            }
            entries.push(Arc::new(entry));
        }
        Ok(Self {
            plugins: RwLock::new(entries),
            lifecycle: Mutex::new(()),
            catalogs: Catalogs::default(),
            services,
        })
    }

    // Clone handles before calling plugin code; callbacks never hold the registry's data lock.
    fn instances(&self) -> Vec<Arc<Instance>> {
        self.plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn find(&self, id: PluginId) -> Option<Arc<Instance>> {
        self.plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|p| p.manifest.id == id)
            .cloned()
    }

    /// Start plugins on the UI thread and publish commands separately from their dynamic catalogs.
    pub fn start(&self) {
        let _guard = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        for entry in self.instances() {
            if !entry.manifest.commands.is_empty() {
                self.catalogs
                    .replace(Slot::Commands(entry.manifest.id), entry.commands());
                self.services.wake();
            }
            entry.plugin.start(self.instance_host(&entry));
        }
    }

    /// Replace a registered plugin on the UI thread, keeping its registration order.
    /// Retire old hosts before stopping the plugin and clear its catalog even if
    /// the replacement publishes asynchronously. Unknown IDs leave the registry unchanged.
    pub fn replace(&self, plugin: Arc<dyn Plugin>) -> Result<(), String> {
        let next = Arc::new(Instance::new(plugin));
        let id = next.manifest.id;
        let _guard = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        let old = self
            .find(id)
            .ok_or_else(|| format!("Unknown plugin: {id}"))?;
        // Wait for suggestions already in progress before stopping this instance.
        *old.replaced.write().unwrap_or_else(|e| e.into_inner()) = true;
        old.stop();
        let commands = next.commands();
        {
            let mut entries = self.plugins.write().unwrap_or_else(|e| e.into_inner());
            let slot = entries
                .iter_mut()
                .find(|p| p.manifest.id == id)
                .ok_or_else(|| format!("Unknown plugin: {id}"))?;
            self.catalogs.replace(Slot::Items(id), Vec::new());
            self.catalogs.replace(Slot::Commands(id), commands);
            *slot = next.clone();
        }
        next.plugin.start(self.instance_host(&next));
        self.services.wake();
        Ok(())
    }

    fn instance_host(&self, entry: &Instance) -> Host {
        Host {
            plugin: entry.manifest.id,
            active: entry.active.clone(),
            catalogs: self.catalogs.clone(),
            services: self.services.clone(),
        }
    }

    /// Create a thread-safe host bound to the current instance of this plugin.
    pub fn host(&self, plugin: PluginId) -> Host {
        if let Some(entry) = self.find(plugin) {
            return self.instance_host(&entry);
        }
        Host {
            plugin,
            active: Arc::new(Mutex::new(true)),
            catalogs: self.catalogs.clone(),
            services: self.services.clone(),
        }
    }

    /// Clone the registered manifests in startup order without calling plugins.
    pub fn manifests(&self) -> Vec<Manifest> {
        self.instances()
            .iter()
            .map(|p| p.manifest.clone())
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
        let entries = self.plugins.read().unwrap_or_else(|e| e.into_inner());
        let mut snapshot = self.catalogs.snapshot();
        let plugins = entries.clone();
        move || {
            let mut suggestions = Vec::new();
            for entry in &plugins {
                let replaced = entry.replaced.read().unwrap_or_else(|e| e.into_inner());
                let id = entry.manifest.id;
                if !*replaced {
                    suggestions.push((id, plugin_items(id, entry.plugin.suggest(&q))));
                } else {
                    let slots = Arc::make_mut(&mut snapshot.0);
                    slots.remove(&Slot::Items(id));
                    slots.remove(&Slot::Commands(id));
                }
            }
            let mut hits = search(&snapshot, suggestions, &q, &frecency, limit);
            // Another plugin may have been replaced while gathering or ranking.
            for entry in &plugins {
                if *entry.replaced.read().unwrap_or_else(|e| e.into_inner()) {
                    hits.retain(|hit| hit.item.plugin != entry.manifest.id);
                }
            }
            hits
        }
    }

    /// Route the owned payload synchronously to its plugin on the UI thread.
    pub fn perform(&self, item: &ItemRef, p: Payload) -> Outcome {
        self.find(item.plugin).map_or_else(
            || Outcome::Done(vec![]),
            |entry| entry.plugin.perform(p, &self.instance_host(&entry)),
        )
    }
    /// Open the owning plugin’s command on the UI thread and return its view.
    pub fn open(&self, cmd: &CommandRef) -> Option<Box<dyn View>> {
        let entry = self.find(cmd.plugin)?;
        entry.plugin.open(&cmd.command, self.instance_host(&entry))
    }
    /// Deliver a borrowed event synchronously to subscribed plugins on the UI thread.
    pub fn dispatch(&self, ev: &Event) {
        let topic = match ev {
            Event::ClipboardChanged(_) => Topic::Clipboard,
            Event::PanelShown => Topic::PanelShown,
        };
        for entry in self.instances() {
            if entry.manifest.subscriptions.contains(&topic) {
                entry.plugin.on_event(ev, &self.instance_host(&entry))
            }
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        for entry in self.plugins.get_mut().unwrap_or_else(|e| e.into_inner()) {
            entry.stop();
        }
    }
}
