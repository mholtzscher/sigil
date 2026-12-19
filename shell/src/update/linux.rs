// Adapted from anomalyco/hex (MIT, Copyright (c) 2026 Christopher Langton)
use super::receipt::Receipt;
use semver::Version;
use std::{
    fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn self_update_root(receipt: &Receipt, current_exe: &Path) -> Option<PathBuf> {
    let root = receipt.root().canonicalize().ok()?;
    let exe = current_exe.canonicalize().ok()?;
    let meta = exe.metadata().ok()?;
    let dir = exe.parent()?;
    if exe != root.join("current/sigil").canonicalize().ok()?
        || !meta.is_file()
        || meta.uid() != fs::metadata("/proc/self").ok()?.uid()
        || dir.parent()? != root.join("versions")
        || exe.file_name()? != "sigil"
    {
        return None;
    }
    Version::parse(dir.file_name()?.to_str()?).ok()?;
    Some(root)
}

pub fn install(staged_exe: &Path, root: &Path, version: &Version) -> io::Result<PathBuf> {
    // Other Sigil processes must not switch current during pruning.
    let lock = fs::File::open(root)?;
    lock.lock()?;
    let versions = root.join("versions");
    fs::create_dir_all(&versions)?;
    if !versions.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("invalid versions directory"));
    }
    let relative = Path::new("versions").join(version.to_string());
    let dir = root.join(&relative);
    let current = root.join("current");
    let previous = current.canonicalize().ok();
    fs::create_dir_all(&dir)?;
    if dir.canonicalize()? != root.canonicalize()?.join(&relative) {
        return Err(io::Error::other("invalid version directory"));
    }
    let exe = dir.join("sigil");
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    io::copy(&mut fs::File::open(staged_exe)?, &mut tmp)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o755))?;
    tmp.persist(&exe)?;
    let temp = tempfile::tempdir_in(root)?;
    let link = temp.path().join("current");
    symlink(relative, &link)?;
    fs::rename(link, current)?;

    // The switch committed. Cleanup failures must not prevent a restart.
    let running = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok());
    prune(
        root,
        &dir,
        previous.as_deref(),
        running.as_deref().and_then(Path::parent),
    );
    Ok(exe)
}

fn prune(root: &Path, new: &Path, previous: Option<&Path>, running: Option<&Path>) {
    let Ok(current) = root.join("current").canonicalize() else {
        return;
    };
    let Ok(entries) = fs::read_dir(root.join("versions")) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == new
            || !entry.file_type().is_ok_and(|ty| ty.is_dir())
            || !entry
                .file_name()
                .to_str()
                .is_some_and(|name| Version::parse(name).is_ok())
        {
            continue;
        }
        let Ok(dir) = path.canonicalize() else {
            continue;
        };
        if dir != current && Some(dir.as_path()) != previous && Some(dir.as_path()) != running {
            let _ = fs::remove_dir_all(path);
        }
    }
}

pub fn relaunch_after_exit(root: &Path) -> io::Result<()> {
    let pid = std::process::id().to_string();
    if Command::new("systemctl")
        .args([
            "--user",
            "show",
            "-p",
            "MainPID",
            "--value",
            "sigil.service",
        ])
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.trim_ascii() == pid.as_bytes())
    {
        if !Command::new("systemctl")
            .args(["--user", "--no-block", "restart", "sigil.service"])
            .status()?
            .success()
        {
            return Err(io::Error::other("sigil.service restart failed"));
        }
        return Ok(());
    }
    let exe = root.join("current/sigil");
    let spawn = |cmd: &mut Command| {
        cmd.args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec "$2""#,
            "sh",
        ])
        .arg(&pid)
        .arg(&exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
    };
    match spawn(Command::new("setsid").arg("/bin/sh")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => spawn(&mut Command::new("/bin/sh")),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switches_current_and_keeps_previous() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(crate::update::receipt::read(root).is_none());
        fs::write(
            root.join("install.json"),
            serde_json::json!({"schema":1,"method":"script","root":root}).to_string(),
        )
        .unwrap();
        let receipt = crate::update::receipt::read(root).unwrap();
        let staged = root.join("sigil");
        fs::write(&staged, "#!/bin/sh\necho sigil 0.3.0\n").unwrap();
        assert_eq!(self_update_root(&receipt, &staged), None);
        for minor in 1..=3 {
            install(&staged, root, &Version::new(0, minor, 0)).unwrap();
        }
        let exe = root.join("current/sigil");
        assert_eq!(
            self_update_root(&receipt, &exe),
            Some(root.canonicalize().unwrap())
        );
        assert_eq!(
            exe.canonicalize().unwrap(),
            root.canonicalize().unwrap().join("versions/0.3.0/sigil")
        );
        assert!(root.join("versions/0.2.0/sigil").exists());
        assert!(!root.join("versions/0.1.0").exists());
        assert_eq!(
            self_update_root(&receipt, &root.join("versions/0.2.0/sigil")),
            None
        );
        assert_eq!(
            Command::new(exe).arg("--version").output().unwrap().stdout,
            b"sigil 0.3.0\n"
        );
    }

    #[test]
    fn prune_protects_running_current_previous_and_new() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let [old, previous, running, current, new] = [1, 2, 3, 4, 5].map(|n| {
            let path = root.join(format!("versions/0.{n}.0"));
            fs::create_dir_all(&path).unwrap();
            path
        });
        symlink(&current, root.join("current")).unwrap();
        prune(&root, &new, Some(&previous), Some(&running));
        assert!(!old.exists());
        for path in [previous, running, current, new] {
            assert!(path.is_dir());
        }
    }
}
