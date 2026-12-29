//! Root payload: `toggle-incognito`. View: `paste:<id>`, `copy:<id>`,
//! `delete:<id>` or `delete-all`. Saved ids are decimal, private ids are iN.
#[cfg(test)]
mod history_props;
#[cfg(test)]
mod reload_props;
#[cfg(test)]
mod retention_props;
#[cfg(test)]
mod schema_props;
mod store;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
mod view;
#[cfg(test)]
mod view_props;

use serde::Deserialize;
use sigil_core::settings::{FieldKind, SettingField, SettingValue, SettingsSchema};
use sigil_core::*;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use store::{Entry, Store};

const TEXT_LIMIT: usize = 1024 * 1024;
const IMAGE_LIMIT: usize = 25 * 1024 * 1024;

/// Clipboard history settings. Age and count limits both apply, separately
/// to saved and incognito entries. The stricter limit determines what remains.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Maximum days since last use (default 30). Each day is 86,400 seconds.
    pub max_age_days: u32,
    /// Maximum entries per history, newest first (0 or omitted means unlimited).
    #[serde(deserialize_with = "entry_limit")]
    pub max_entries: Option<u32>,
    /// Exact, case-sensitive source bundle IDs to skip (default empty).
    pub ignore_apps: Vec<String>,
}

fn entry_limit<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<u32>, D::Error> {
    Ok(Option::<u32>::deserialize(input)?.filter(|&n| n != 0))
}

/// Editable fields in `[plugins.clipboard]`, in settings page order.
pub fn settings_schema() -> SettingsSchema {
    let defaults = Settings::default();
    let number = FieldKind::Number {
        min: 0.0,
        max: f64::from(u32::MAX),
        integer: true,
    };
    SettingsSchema {
        fields: vec![
            SettingField {
                key: "max_age_days".into(),
                label: "Maximum age (days)".into(),
                help: "Remove entries after this many days since their last use.".into(),
                kind: number.clone(),
                default: SettingValue::Integer(defaults.max_age_days.into()),
            },
            SettingField {
                key: "max_entries".into(),
                label: "Maximum entries".into(),
                help: "Keep the newest entries in each history. Set to 0 for no count limit."
                    .into(),
                kind: number,
                default: SettingValue::Integer(defaults.max_entries.unwrap_or(0).into()),
            },
            SettingField {
                key: "ignore_apps".into(),
                label: "Ignored apps".into(),
                help: "Skip copies from apps whose bundle IDs exactly match this list.".into(),
                kind: FieldKind::List,
                default: SettingValue::List(defaults.ignore_apps),
            },
        ],
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_age_days: 30,
            max_entries: None,
            ignore_apps: vec![],
        }
    }
}

/// Clipboard history with SQLite persistence and an in-memory incognito mode.
/// Captures skip concealed clips, text over 1 MiB and PNGs over 25 MiB.
/// Interlaced PNG decoding is limited to 256 MiB. HTML over 1 MiB and all
/// custom formats are discarded without dropping other supported forms.
pub struct Clipboard(Arc<Inner>);
type Snapshot = Arc<Vec<Entry>>;
struct Inner {
    settings: Settings,
    now: Box<dyn Fn() -> i64 + Send + Sync>,
    enabled: AtomicBool,
    stopped: AtomicBool,
    snapshot: Mutex<Snapshot>,
    queue: Mutex<Queue>,
    store: Mutex<Option<Store>>,
    message_keys: Arc<dyn sigil_message::KeySource>,
}
#[derive(Default)]
struct Queue {
    running: bool,
    jobs: VecDeque<Job>,
}
enum Job {
    Start,
    Prune(i64),
    Capture(Clip, i64),
    Toggle(bool),
    Bump(String, i64),
    Delete(String),
    Clear,
}

impl Clipboard {
    /// Construct without I/O. Plugin startup opens storage on a worker and
    /// restores the incognito flag before processing queued captures.
    pub fn new(settings: Settings) -> Self {
        Self::with_message_keys(settings, Arc::new(String::new()))
    }

    /// Construct with an injected live key source (e.g. the shell vault
    /// provider). The default source resolves to the default key path.
    pub fn with_message_keys(settings: Settings, keys: Arc<dyn sigil_message::KeySource>) -> Self {
        Self::with_clock_and_keys(
            settings,
            || {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64
            },
            keys,
        )
    }
    #[cfg(test)]
    fn with_clock(settings: Settings, now: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Self::with_clock_and_keys(settings, now, Arc::new(String::new()))
    }

    fn with_clock_and_keys(
        settings: Settings,
        now: impl Fn() -> i64 + Send + Sync + 'static,
        keys: Arc<dyn sigil_message::KeySource>,
    ) -> Self {
        Self(Arc::new(Inner {
            settings,
            now: Box::new(now),
            enabled: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            snapshot: Mutex::default(),
            queue: Mutex::default(),
            store: Mutex::default(),
            message_keys: keys,
        }))
    }
}

// Created before spawn so even a rejected job releases the queue. Normal
// completion disarms under the queue lock to avoid racing a new submitter.
struct Drainer {
    inner: Arc<Inner>,
    armed: bool,
}
impl Drop for Drainer {
    fn drop(&mut self) {
        if self.armed {
            self.inner.queue().running = false;
        }
    }
}
impl Drainer {
    fn run(mut self, host: Host) {
        let mut pending = Vec::<store::ThumbnailJob>::new();
        let mut repairs = 0usize;
        let mut reindex = false;
        loop {
            let mut queue = self.inner.queue();
            let Some(job) = queue.jobs.pop_front() else {
                // Yield to user actions between images, decoding outside both locks.
                if !self.inner.stopped.load(Ordering::Acquire) && !pending.is_empty() {
                    drop(queue);
                    if reindex {
                        if let Ok(slot) = self.inner.store.lock()
                            && let Some(store) = slot.as_ref()
                        {
                            store.reindex(&mut pending);
                        }
                        reindex = false;
                    }
                    let Some(job) = pending.pop() else { continue };
                    if let Err(err) = self.inner.backfill(job) {
                        eprintln!("Clipboard thumbnail: {err}");
                    }
                    // Publish the newest rows early, then grow batches to avoid
                    // cloning the whole history per image. User jobs also publish.
                    repairs += 1;
                    if (pending.is_empty() || (repairs >= 8 && repairs.is_power_of_two()))
                        && let Ok(slot) = self.inner.store.lock()
                        && let Some(store) = slot.as_ref()
                    {
                        *self.inner.snapshot() = store.snapshot();
                        drop(slot);
                        host.wake();
                    }
                    continue;
                }
                queue.running = false;
                self.armed = false;
                return;
            };
            drop(queue);
            let start = matches!(job, Job::Start);
            if let Err(err) = self.inner.apply(job, &host) {
                eprintln!("Clipboard history: {err}");
            }
            if start
                && let Ok(slot) = self.inner.store.lock()
                && let Some(store) = slot.as_ref()
            {
                pending = store.thumbnail_jobs();
            } else if !pending.is_empty() {
                // Refresh positions once after a burst of queued edits.
                reindex = true;
            }
        }
    }
}

impl Inner {
    fn message_key_source(&self) -> Arc<dyn sigil_message::KeySource> {
        self.message_keys.clone()
    }
    fn backfill(&self, job: store::ThumbnailJob) -> store::Result<()> {
        let cache = {
            let slot = self.store.lock().map_err(|_| "store poisoned")?;
            if self.stopped.load(Ordering::Acquire) || slot.is_none() {
                return Ok(());
            }
            job.open_cache()?
        };
        let prepared = job.prepare(cache)?;
        let mut slot = self.store.lock().map_err(|_| "store poisoned")?;
        if !self.stopped.load(Ordering::Acquire)
            && let Some(store) = slot.as_mut()
        {
            store.install_thumbnail(job, prepared)?;
        }
        Ok(())
    }
    // Snapshots are immutable and queue operations preserve FIFO order.
    // Never reuse a poisoned store: its privacy state may be inconsistent.
    fn snapshot(&self) -> std::sync::MutexGuard<'_, Snapshot> {
        self.snapshot.lock().unwrap_or_else(|err| err.into_inner())
    }
    fn full_clip(&self, entry: &Entry) -> store::Result<Clip> {
        let mut clip = (*entry.clip).clone();
        if entry.deferred {
            self.store
                .lock()
                .map_err(|_| "store poisoned")?
                .as_ref()
                .ok_or("store unavailable")?
                .restore(&entry.id, &mut clip)?;
        }
        Ok(clip)
    }
    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|err| err.into_inner())
    }
    fn submit(self: &Arc<Self>, host: &Host, job: Job) {
        let mut queue = self.queue();
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        queue.jobs.push_back(job);
        if queue.running {
            return;
        }
        queue.running = true;
        drop(queue);
        let guard = Drainer {
            inner: self.clone(),
            armed: true,
        };
        let worker = host.clone();
        host.spawn(move || guard.run(worker));
    }
    fn apply(&self, job: Job, host: &Host) -> store::Result<()> {
        let mut slot = self
            .store
            .lock()
            .map_err(|_| "store poisoned; capture disabled")?;
        if self.stopped.load(Ordering::Acquire) {
            return Ok(());
        }
        let start = matches!(job, Job::Start);
        if start {
            let store = Store::open(host.data_dir(), &self.settings, (self.now)())?;
            self.enabled.store(store.private, Ordering::Release);
            *slot = Some(store);
        }
        let Some(store) = slot.as_mut() else {
            return Ok(());
        };
        let publish = start || matches!(job, Job::Toggle(_));
        let result = store.update(job, &self.settings);
        *self.snapshot() = store.snapshot();
        drop(slot);
        if publish {
            let state = if self.enabled.load(Ordering::Acquire) {
                "Off"
            } else {
                "On"
            };
            let title = format!("Turn Clipboard Incognito {state}");
            let mut item = Item::new(
                "incognito",
                title.clone(),
                Action::new(title, Payload("toggle-incognito".into())),
            )
            .keyword("clipboard")
            .keyword("incognito")
            .keyword("private")
            .icon(Icon::Symbol("clipboard-off"));
            if result.is_err() {
                item = item.subtitle("Setting not saved");
            }
            host.publish(vec![item]);
        } else {
            host.wake();
        }
        result
    }
}

impl Plugin for Clipboard {
    fn manifest(&self) -> Manifest {
        Manifest::new("clipboard", "Clipboard")
            .subscribe(Topic::Clipboard)
            .subscribe(Topic::PanelShown)
            .command(
                Command::view("history", "Clipboard History")
                    .icon(Icon::Symbol("clipboard"))
                    .hotkey("cmd+alt+v"),
            )
    }
    fn start(&self, host: Host) {
        self.0.submit(&host, Job::Start)
    }
    fn stop(&self) {
        self.0.stopped.store(true, Ordering::Release);
        self.0.queue().jobs.clear();
        // Finish any in-flight write before the replacement opens the same DB.
        // The drainer may already have popped a toggle. Compare the requested
        // mode with the store after synchronizing, rather than scanning the queue.
        if let Ok(mut slot) = self.0.store.lock()
            && let Some(mut store) = slot.take()
        {
            let requested = self.0.enabled.load(Ordering::Acquire);
            if requested != store.private
                && let Err(err) = store.update(Job::Toggle(requested), &self.0.settings)
            {
                eprintln!("Clipboard history: could not save incognito mode: {err}");
            }
        }
        *self.0.snapshot() = Snapshot::default();
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        (cmd.0 == "history").then(|| {
            self.0.submit(&host, Job::Prune((self.0.now)()));
            view::history(self.0.clone(), host)
        })
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        if p.0.as_ref() != "toggle-incognito" {
            return Outcome::Done(vec![Effect::Hud("Unknown clipboard action".into())]);
        }
        let on = !self.0.enabled.fetch_xor(true, Ordering::AcqRel);
        self.0.submit(host, Job::Toggle(on));
        let state = if on { "on" } else { "off" };
        Outcome::Done(vec![Effect::Hud(format!("Clipboard Incognito {state}"))])
    }
    fn on_event(&self, event: &Event, host: &Host) {
        let Event::ClipboardChanged(c) = event else {
            self.0.submit(host, Job::Prune((self.0.now)()));
            return;
        };
        if c.concealed
            || c.source_app
                .as_ref()
                .is_some_and(|app| self.0.settings.ignore_apps.contains(app))
            || c.text.as_ref().is_some_and(|t| t.len() > TEXT_LIMIT)
            || c.image_png.as_ref().is_some_and(|b| b.len() > IMAGE_LIMIT)
        {
            return;
        }
        let clip = Clip {
            text: c.text.clone(),
            html: c.html.as_ref().filter(|h| h.len() <= TEXT_LIMIT).cloned(),
            image_png: c.image_png.clone(),
            files: c.files.clone(),
            url: c.url.clone(),
            source_app: c.source_app.clone(),
            ..Default::default()
        };
        self.0.submit(host, Job::Capture(clip, (self.0.now)()))
    }
}
