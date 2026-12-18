use crate::ItemRef;
use std::{
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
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
        Self { path, entries }
    }
    pub fn record(&mut self, item: &ItemRef, now_unix_secs: u64) {
        let e = self.entries.entry(item.clone()).or_insert(Entry {
            count: 0,
            last_used_unix_secs: 0,
        });
        e.count = e.count.saturating_add(1);
        e.last_used_unix_secs = now_unix_secs
    }
    /// Replace history only after syncing a sibling temporary file.
    pub fn save(&self) -> io::Result<()> {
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
            serde_json::to_writer(&mut file, &self.entries)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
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
