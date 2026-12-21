use crate::{ItemRef, write_atomic};
use std::{
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    sync::{Arc, Mutex},
};
#[derive(serde::Serialize, serde::Deserialize)]
struct Entry {
    count: u64,
    last_used_unix_secs: u64,
}
/// Persistent usage history owned by the shell.
pub struct Frecency {
    path: PathBuf,
    entries: HashMap<ItemRef, Entry>,
    cached: Option<(u64, Arc<FrecencySnapshot>)>,
    next: AtomicU64,
    committed: Arc<Mutex<u64>>,
}
/// Decayed usage counts at a fixed instant.
pub type FrecencySnapshot = HashMap<ItemRef, f64>;
impl Frecency {
    /// Treat inaccessible or malformed history as a fresh start.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let entries = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            entries,
            cached: None,
            next: AtomicU64::new(1),
            committed: Default::default(),
        }
    }
    /// Update usage in memory without touching the filesystem.
    pub fn record(&mut self, item: &ItemRef, now_unix_secs: u64) {
        self.cached = None;
        let e = self.entries.entry(item.clone()).or_insert(Entry {
            count: 0,
            last_used_unix_secs: 0,
        });
        e.count = e.count.saturating_add(1);
        e.last_used_unix_secs = now_unix_secs
    }
    /// Serialize on the caller's thread. Move the resulting save to a worker for disk I/O.
    pub fn pending_save(&self) -> io::Result<PendingSave> {
        Ok(PendingSave {
            path: self.path.clone(),
            bytes: serde_json::to_vec(&self.entries)?,
            sequence: self.next.fetch_add(1, Ordering::Relaxed),
            committed: self.committed.clone(),
        })
    }
    /// Share scores evaluated on first request until the next record or minute change.
    pub fn snapshot_shared(&mut self, now_unix_secs: u64) -> Arc<FrecencySnapshot> {
        let bucket = now_unix_secs / 60;
        if let Some((minute, scores)) = &self.cached
            && *minute == bucket
        {
            return Arc::clone(scores);
        }
        let scores = Arc::new(self.snapshot(now_unix_secs));
        self.cached = Some((bucket, Arc::clone(&scores)));
        scores
    }

    /// Halve the weight every three days since the last use.
    pub fn snapshot(&self, now_unix_secs: u64) -> FrecencySnapshot {
        self.entries
            .iter()
            .map(|(id, e)| {
                let age = now_unix_secs.saturating_sub(e.last_used_unix_secs) as f64;
                (id.clone(), e.count as f64 * (-age / 259200.).exp2())
            })
            .collect()
    }
}

/// Owned history snapshot. Later saves from the same owner take precedence regardless of worker completion order.
#[derive(Clone)]
pub struct PendingSave {
    path: PathBuf,
    bytes: Vec<u8>,
    sequence: u64,
    committed: Arc<Mutex<u64>>,
}
impl PendingSave {
    /// Replace history only after syncing a sibling temporary file.
    pub fn write(self) -> io::Result<()> {
        let mut committed = self.committed.lock().unwrap_or_else(|e| e.into_inner());
        if self.sequence <= *committed {
            return Ok(());
        }
        write_atomic(&self.path, &self.bytes)?;
        *committed = self.sequence;
        Ok(())
    }
}
