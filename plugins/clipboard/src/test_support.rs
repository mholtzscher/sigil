//! Test-only storage and scheduling for clipboard and emoji reload properties.
use sigil_core::Services;
use std::{path::PathBuf, sync::Mutex};
use tempfile::TempDir;

pub(crate) fn test_dir() -> TempDir {
    tempfile::tempdir_in("/dev/shm")
        .or_else(|_| tempfile::tempdir())
        .expect("create isolated test directory")
}

type Job = Box<dyn FnOnce() + Send>;

pub(crate) struct ReloadWorkers {
    root: TempDir,
    jobs: Mutex<Vec<Job>>,
}

impl ReloadWorkers {
    pub(crate) fn new() -> Self {
        Self {
            root: test_dir(),
            jobs: Mutex::default(),
        }
    }

    pub(crate) fn take(&self) -> Vec<Job> {
        std::mem::take(&mut *self.jobs.lock().unwrap())
    }

    // Only run the current batch. Jobs it spawns remain queued for the next drain.
    pub(crate) fn drain_reverse(&self) {
        for job in self.take().into_iter().rev() {
            job();
        }
    }
}

impl Services for ReloadWorkers {
    fn spawn(&self, job: Job) {
        self.jobs.lock().unwrap().push(job);
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.root.path().into()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
