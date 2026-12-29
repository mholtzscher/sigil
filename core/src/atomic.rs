use std::{
    fs,
    io::{self, Write},
    path::Path,
};

/// Atomically replace `path` with `bytes`, creating missing parent directories.
///
/// Writes and syncs a sibling temporary file before renaming it into place.
/// Retries name collisions and removes the temporary file on failure.
/// This blocks on filesystem I/O; call it on a worker thread.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_inner(path, bytes, false)
}

/// Like [`write_atomic`], but creates the temporary file with mode `0600` on
/// Unix so the contents stay owner-only from creation, before any bytes are
/// written. Other callers keep the default permissions.
pub(crate) fn write_atomic_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_inner(path, bytes, true)
}

fn write_atomic_inner(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected a file path"))?;
    fs::create_dir_all(dir)?;
    let mut attempt = 0u64;
    let (tmp, mut file) = loop {
        let tmp = dir.join(format!(".sigil-{}-{attempt}.tmp", std::process::id()));
        attempt += 1;
        if tmp == path {
            continue;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
