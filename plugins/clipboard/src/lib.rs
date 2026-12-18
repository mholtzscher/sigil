//! Root payload: `toggle-incognito`. View: `paste:<id>`, `copy:<id>`,
//! `delete:<id>` or `delete-all`. Saved ids are decimal, private ids are iN.
#[cfg(test)]
mod history_props;
#[cfg(test)]
mod retention_props;
mod store;
#[cfg(test)]
mod tests;
mod view;
#[cfg(test)]
mod view_props;

use launcher_core::*;
use serde::Deserialize;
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
    /// Maximum entries per history, newest first (default no count limit).
    pub max_entries: Option<u32>,
    /// Exact, case-sensitive source bundle IDs to skip (default empty).
    pub ignore_apps: Vec<String>,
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
    snapshot: Mutex<Snapshot>,
    queue: Mutex<Queue>,
    store: Mutex<Option<Store>>,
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
        Self::with_clock(settings, || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64
        })
    }
    fn with_clock(settings: Settings, now: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Self(Arc::new(Inner {
            settings,
            now: Box::new(now),
            enabled: AtomicBool::new(false),
            snapshot: Mutex::default(),
            queue: Mutex::default(),
            store: Mutex::default(),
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
        loop {
            let mut queue = self.inner.queue();
            let Some(job) = queue.jobs.pop_front() else {
                queue.running = false;
                self.armed = false;
                return;
            };
            drop(queue);
            if let Err(err) = self.inner.apply(job, &host) {
                eprintln!("Clipboard history: {err}");
            }
        }
    }
}

impl Inner {
    // Snapshots are immutable and queue operations preserve FIFO order.
    // Never reuse a poisoned store: its privacy state may be inconsistent.
    fn snapshot(&self) -> std::sync::MutexGuard<'_, Snapshot> {
        self.snapshot.lock().unwrap_or_else(|err| err.into_inner())
    }
    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|err| err.into_inner())
    }
    fn submit(self: &Arc<Self>, host: &Host, job: Job) {
        let mut queue = self.queue();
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
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        (cmd.0 == "history").then(|| {
            self.0.submit(&host, Job::Prune((self.0.now)()));
            view::history(self.0.clone())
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
