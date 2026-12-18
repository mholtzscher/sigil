use launcher_core::Services;
use std::{path::PathBuf, sync::OnceLock};

/// Rune wakes the UI after worker publication. Fixture jobs join before scripted input advances.
#[derive(Default)]
pub(crate) struct Workers {
    pub wake: OnceLock<rune::Waker>,
    pub fixture: bool,
    pub sandbox: Option<tempfile::TempDir>,
    /// Tests may hold work across frame boundaries and release it deterministically.
    #[cfg(test)]
    pub deferred: OnceLock<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>>,
}

impl Services for Workers {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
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
