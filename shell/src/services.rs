use launcher_core::{Effect, PluginId, Services};
use std::{
    cell::Cell,
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};
type Batch = (u64, PluginId, Vec<Effect>);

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
    pub sandbox: Option<tempfile::TempDir>,
    /// Tests may hold work across frame boundaries and release it deterministically.
    #[cfg(test)]
    pub deferred: OnceLock<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>>,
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
    fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((self.origin(), plugin, effects));
        self.wake();
    }
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        let generation = self.origin();
        let job = Box::new(move || {
            let previous = JOB_ACTION.replace(Some(generation));
            job();
            JOB_ACTION.set(previous);
        });
        #[cfg(test)]
        if let Some(queue) = self.deferred.get() {
            queue.send(job).expect("test queue must remain open");
            return;
        }
        if self.fixture {
            std::thread::scope(|scope| {
                scope.spawn(job);
            });
        } else if let Err(e) = rune::task::spawn("launcher", job) {
            eprintln!("Cannot schedule launcher job: {e}");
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
        dirs::data_dir().unwrap_or_default().join("launcher")
    }
    fn cache_dir(&self) -> PathBuf {
        if let Some(dir) = &self.sandbox {
            return dir.path().join("cache");
        }
        dirs::cache_dir().unwrap_or_default().join("launcher")
    }
}
