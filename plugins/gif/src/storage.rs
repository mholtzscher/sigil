use super::*;
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    time::SystemTime,
};
use uuid::Uuid;

impl Shared {
    pub(super) fn customer(&self, host: &Host) -> &str {
        self.customer.get_or_init(|| {
            let path = host.data_dir().join("customer_id");
            if let Ok(id) = fs::read_to_string(&path)
                && Uuid::parse_str(&id).is_ok_and(|id| id.get_version_num() == 4)
            {
                return id;
            }
            let id = Uuid::new_v4().to_string();
            let _ = write_atomic(&path, id.as_bytes());
            id
        })
    }
    pub(super) fn recent(&self, host: &Host) -> Vec<GifItem> {
        fs::read(host.data_dir().join("recent.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    pub(super) fn record(&self, host: &Host, item: GifItem) {
        let _guard = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        if self.stopped() {
            return;
        }
        let mut recent = self.recent(host);
        recent.retain(|r| r.slug != item.slug);
        recent.insert(0, item);
        recent.truncate(50);
        if let Ok(data) = serde_json::to_vec(&recent) {
            let _ = write_atomic(&host.data_dir().join("recent.json"), &data);
        }
    }
    pub(super) fn download(&self, item: &GifItem) -> io::Result<Clip> {
        self.download_with_cleanup(item, |path, size| self.cleanup(Some(path), size))
    }
    pub(super) fn download_with_cleanup(
        &self,
        item: &GifItem,
        cleanup: impl FnOnce(&std::path::Path, u64) -> io::Result<()>,
    ) -> io::Result<Clip> {
        let path = self.cache.join(format!("{:016x}.gif", hash(&item.slug)));
        let mut bytes = Vec::new();
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= LIMIT as u64) {
            fs::File::open(&path)?
                .take(LIMIT as u64 + 1)
                .read_to_end(&mut bytes)?;
        }
        let hit = !bytes.is_empty();
        if !hit {
            bytes = self
                .provider
                .fetch(&item.gif, LIMIT)
                .map_err(io::Error::other)?;
        }
        if bytes.is_empty() || bytes.len() > LIMIT || bytes.len() as u64 > self.budget {
            return Err(io::Error::other("GIF outside cache limits"));
        }
        let _guard = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        if self.stopped() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.cache)?;
        fs::set_permissions(&self.cache, fs::Permissions::from_mode(0o700))?;
        if hit && path.exists() {
            fs::File::open(&path)?.set_modified(SystemTime::now())?;
        } else {
            write_atomic(&path, &bytes)?;
        }
        // The new file is usable even when an older cache entry cannot be inspected or removed.
        let _ = cleanup(&path, bytes.len() as u64);
        let bytes: Arc<[u8]> = bytes.into();
        Ok(Clip {
            files: vec![path],
            custom: vec![
                ("com.compuserve.gif".into(), bytes.clone()),
                ("image/gif".into(), bytes),
            ],
            url: Some(item.gif.clone()),
            ..Clip::default()
        })
    }
    pub(super) fn enforce_budget(&self) {
        let _guard = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        if !self.stopped() {
            // Startup has no newly downloaded file to protect from eviction.
            let _ = self.cleanup(None, 0);
        }
    }
    fn cleanup(&self, keep: Option<&std::path::Path>, mut total: u64) -> io::Result<()> {
        let mut others = Vec::new();

        for entry in fs::read_dir(&self.cache)? {
            let entry = entry?;
            let file = entry.path();
            if Some(file.as_path()) != keep
                && file.extension().is_some_and(|s| s == "gif")
                && entry.file_type()?.is_file()
            {
                let meta = entry.metadata()?;
                total = total.saturating_add(meta.len());
                others.push((meta.modified()?, file, meta.len()));
            }
        }
        others.sort_unstable();
        for (_, file, len) in others {
            if total <= self.budget {
                break;
            }
            if fs::remove_file(file).is_ok() {
                total -= len;
            }
        }
        Ok(())
    }
}
