use sigil_core::{Effect, PluginId, Services};
use std::{
    cell::Cell,
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
type Batch = (u64, PluginId, Vec<Effect>);
#[cfg(test)]
type DelayedJob = (Duration, Box<dyn FnOnce() + Send>);

// Host::emit carries only a plugin ID. Propagate the originating action through
// Host::spawn, including nested jobs; direct emits use the last executed action.
thread_local! {
    static JOB_ACTION: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Rune wakes the UI after worker publication. Fixture jobs join before scripted input advances.
#[derive(Default)]
pub(crate) struct Workers {
    pub(super) last_action: AtomicU64,
    pub(super) queue: Mutex<Vec<Batch>>,
    pub wake: OnceLock<rune::Waker>,
    pub fixture: bool,
    pub fixture_clipboard: Option<rune::clipboard::MemoryClipboard>,
    pub sandbox: Option<tempfile::TempDir>,
    /// Optional scheduler for hosts that control when queued work runs.
    pub deferred: OnceLock<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>>,
    /// Test-only delayed queue, separate so settling immediate work cannot
    /// spin on a repeating timer.
    #[cfg(test)]
    pub deferred_after: OnceLock<std::sync::mpsc::Sender<DelayedJob>>,
}

impl Workers {
    fn origin(&self) -> u64 {
        JOB_ACTION
            .get()
            .unwrap_or_else(|| self.last_action.load(Ordering::Relaxed))
    }
    /// Release the queue lock before executing effects that can emit further work.
    pub fn drain(&self, generation: u64) -> Vec<Batch> {
        let mut batches =
            std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()));
        for (origin, _, effects) in &mut batches {
            if *origin != generation {
                effects.retain(|e| matches!(e, Effect::Hud(_) | Effect::SensitiveHud { .. }));
            }
        }
        batches.retain(|(_, _, effects)| !effects.is_empty());
        batches
    }
}
impl Services for Workers {
    fn read_clipboard_text(&self, reply: Box<dyn FnOnce(Option<String>) + Send>) {
        let fixture = self.fixture;
        let board = self.fixture_clipboard.clone();
        // Keep the read and reply in the originating action's worker context.
        self.spawn(Box::new(move || {
            const TEXT: &str = "text/plain;charset=utf-8";
            let types = if fixture {
                let Some(board) = &board else {
                    return reply(None);
                };
                board.available_formats()
            } else {
                rune::clipboard::clipboard_available_formats()
            };
            if crate::capture::concealed(&types) {
                return reply(None);
            }
            let read = |mime: &str| {
                if fixture {
                    board.as_ref().and_then(|b| b.read_format(mime))
                } else {
                    rune::clipboard::clipboard_read_format(mime)
                }
            };
            let bytes = read(TEXT).or_else(|| read("text/plain"));
            reply(
                bytes
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.is_empty()),
            );
        }));
    }
    fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((self.origin(), plugin, effects));
        self.wake();
    }
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        self.spawn_after(Duration::ZERO, job);
    }
    fn spawn_after(&self, delay: Duration, job: Box<dyn FnOnce() + Send>) {
        let generation = self.origin();
        let job = Box::new(move || {
            let previous = JOB_ACTION.replace(Some(generation));
            job();
            JOB_ACTION.set(previous);
        });
        #[cfg(test)]
        if !delay.is_zero()
            && let Some(queue) = self.deferred_after.get()
        {
            let _ = queue.send((delay, job));
            return;
        }
        if let Some(queue) = self.deferred.get() {
            // A closed scheduler has stopped accepting work.
            let _ = queue.send(job);
            return;
        }
        if self.fixture {
            std::thread::scope(|scope| {
                scope.spawn(job);
            });
        } else {
            let result = if delay.is_zero() {
                rune::task::spawn("sigil", job)
            } else {
                rune::task::spawn_after("sigil", delay, job)
            };
            if let Err(e) = result {
                eprintln!("Cannot schedule Sigil job: {e}");
            }
        }
    }
    fn wake(&self) {
        if let Some(wake) = self.wake.get() {
            wake()
        }
    }
    fn data_dir(&self) -> PathBuf {
        if let Some(dir) = &self.sandbox {
            return dir.path().join("data");
        }
        dirs::data_dir().unwrap_or_default().join("sigil")
    }
    fn cache_dir(&self) -> PathBuf {
        if let Some(dir) = &self.sandbox {
            return dir.path().join("cache");
        }
        dirs::cache_dir().unwrap_or_default().join("sigil")
    }
}
