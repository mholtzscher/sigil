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
    catalogs: Catalogs,
    services: Arc<dyn Services>,
}
impl Host {
    /// Return the plugin namespace bound to this host.
    pub fn plugin(&self) -> PluginId {
        self.plugin
    }
    /// Replace only this plugin’s catalog from any thread and wake the UI. Registry-owned `command/` keys are discarded.
    pub fn publish(&self, items: Vec<Item>) {
        self.catalogs.publish(self.plugin, items);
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
    /// the UI thread with the normal dismissal policy.
    pub fn emit(&self, effects: Vec<Effect>) {
        self.services.emit(self.plugin, effects);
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
/// Stable plugin registration order and shared searchable data.
pub struct Registry {
    plugins: Vec<(Manifest, Arc<dyn Plugin>)>,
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
        let mut entries = vec![];
        for p in plugins {
            let m = p.manifest();
            if !seen.insert(m.id) {
                return Err(RegistryError(m.id));
            }
            entries.push((m, p))
        }
        Ok(Self {
            plugins: entries,
            catalogs: Catalogs::default(),
            services,
        })
    }
    /// Start plugins on the UI thread and publish commands separately from their dynamic catalogs.
    pub fn start(&self) {
        for (m, p) in &self.plugins {
            if !m.commands.is_empty() {
                let items = m
                    .commands
                    .iter()
                    .map(|c| {
                        Item::new(
                            format!("{COMMAND_PREFIX}{}", c.id.0),
                            c.title,
                            Action::new(
                                "Open",
                                Effect::OpenCommand(CommandRef {
                                    plugin: m.id,
                                    command: c.id,
                                }),
                            ),
                        )
                        .icon(c.icon.clone())
                    })
                    .collect();
                self.catalogs.replace(Slot::Commands(m.id), items);
                self.services.wake();
            }
            p.start(self.host(m.id))
        }
    }
    /// Create a thread-safe host scoped to the supplied plugin namespace.
    pub fn host(&self, plugin: PluginId) -> Host {
        Host {
            plugin,
            catalogs: self.catalogs.clone(),
            services: self.services.clone(),
        }
    }
    /// Clone the registered manifests in startup order without calling plugins.
    pub fn manifests(&self) -> Vec<Manifest> {
        self.plugins.iter().map(|(m, _)| m.clone()).collect()
    }
    /// Read the catalog revision on the UI thread to detect background publications.
    pub fn catalog_version(&self) -> u64 {
        self.catalogs.version()
    }
    /// Capture the current catalog. Run the returned job off the UI thread to gather suggestions and rank results.
    pub fn search_job(
        &self,
        q: Query,
        frecency: FrecencySnapshot,
        limit: usize,
    ) -> impl FnOnce() -> Vec<Hit> + Send + 'static {
        let snapshot = self.catalogs.snapshot();
        let plugins: Vec<_> = self
            .plugins
            .iter()
            .map(|(m, p)| (m.id, p.clone()))
            .collect();
        move || {
            let suggestions = plugins
                .into_iter()
                .map(|(id, p)| (id, plugin_items(id, p.suggest(&q))))
                .collect();
            search(&snapshot, suggestions, &q, &frecency, limit)
        }
    }
    fn find(&self, id: PluginId) -> Option<&dyn Plugin> {
        self.plugins
            .iter()
            .find(|(m, _)| m.id == id)
            .map(|(_, p)| p.as_ref())
    }
    /// Route the owned payload synchronously to its plugin on the UI thread.
    pub fn perform(&self, item: &ItemRef, p: Payload) -> Outcome {
        self.find(item.plugin).map_or_else(
            || Outcome::Done(vec![]),
            |plugin| plugin.perform(p, &self.host(item.plugin)),
        )
    }
    /// Open the owning plugin’s command on the UI thread and return its view.
    pub fn open(&self, cmd: &CommandRef) -> Option<Box<dyn View>> {
        self.find(cmd.plugin)?
            .open(&cmd.command, self.host(cmd.plugin))
    }
    /// Deliver a borrowed event synchronously to subscribed plugins on the UI thread.
    pub fn dispatch(&self, ev: &Event) {
        let topic = match ev {
            Event::ClipboardChanged(_) => Topic::Clipboard,
            Event::PanelShown => Topic::PanelShown,
        };
        for (m, p) in &self.plugins {
            if m.subscriptions.contains(&topic) {
                p.on_event(ev, &self.host(m.id))
            }
        }
    }
}
