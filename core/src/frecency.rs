use crate::ItemRef;
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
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
            next: AtomicU64::new(1),
            committed: Default::default(),
        }
    }
    /// Update usage in memory without touching the filesystem.
    pub fn record(&mut self, item: &ItemRef, now_unix_secs: u64) {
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
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?
        }
        let (tmp, mut file) = loop {
            let tmp = self.path.with_file_name(format!(
                ".history-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::File::create_new(&tmp) {
                Ok(f) => break (tmp, f),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let result = (|| {
            file.write_all(&self.bytes)?;
            file.sync_all()?;
            drop(file);
            // Serialize only the commit so slow writes cannot roll back newer history.
            let mut committed = self.committed.lock().unwrap_or_else(|e| e.into_inner());
            if self.sequence <= *committed {
                return fs::remove_file(&tmp);
            }
            fs::rename(&tmp, &self.path)?;
            *committed = self.sequence;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}
