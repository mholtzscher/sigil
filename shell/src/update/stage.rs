// Adapted from anomalyco/hex (MIT, Copyright (c) 2026 Christopher Langton)
use super::{UpdateError, feed::Target, verify};
use semver::Version;
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

pub fn stage(
    bytes: Vec<u8>,
    version: &Version,
    target_key: &str,
    target: &Target,
    cache: &Path,
) -> Result<PathBuf, UpdateError> {
    stage_with(&bytes, version, target_key, target, cache, verify::verify)
}

pub(super) fn stage_with(
    bytes: &[u8],
    version: &Version,
    target_key: &str,
    target: &Target,
    cache: &Path,
    verify: impl FnOnce(&[u8], &str, &Version, &Target) -> Result<(), verify::VerifyError>,
) -> Result<PathBuf, UpdateError> {
    verify(bytes, target_key, version, target)?;
    let updates = cache.join("updates");
    fs::create_dir_all(&updates).map_err(stage_error)?;
    if !updates.symlink_metadata().map_err(stage_error)?.is_dir() {
        return Err(stage_error("invalid updates directory"));
    }
    // Serialize cleanup with extraction so it cannot remove a partial stage.
    let lock = fs::File::open(&updates).map_err(stage_error)?;
    lock.lock().map_err(stage_error)?;
    let dir = tempfile::Builder::new()
        .prefix(&format!("{version}-"))
        .tempdir_in(&updates)
        .map_err(stage_error)?;
    let staged = extract(bytes, version, target_key, dir.path()).map_err(stage_error)?;
    let keep = dir.keep();
    if let Ok(entries) = fs::read_dir(updates) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path != keep {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
    Ok(staged)
}

fn stage_error(error: impl std::fmt::Display) -> UpdateError {
    format!("Couldn't prepare the update: {error}").into()
}

fn output(cmd: &mut Command) -> io::Result<Vec<u8>> {
    let result = cmd.output()?;
    if !result.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).into_owned(),
        ));
    }
    Ok(result.stdout)
}

fn extract(bytes: &[u8], version: &Version, key: &str, dir: &Path) -> Result<PathBuf, UpdateError> {
    let suffix = match key {
        "linux-x64" => "tar.gz",
        "macos-arm64" => "zip",
        _ => return Err("unsupported update target".into()),
    };
    let archive = dir.join(format!("sigil-{version}-{key}.{suffix}"));
    sigil_core::write_atomic(&archive, bytes)?;
    if key == "linux-x64" {
        let tar = |flags: &str| {
            let mut cmd = Command::new("tar");
            cmd.env_remove("TAR_OPTIONS").arg(flags).arg(&archive);
            cmd
        };
        if output(&mut tar("-tzf"))? != b"sigil\n" || !output(&mut tar("-tvzf"))?.starts_with(b"-")
        {
            return Err("expected one regular sigil file".into());
        }
        output(tar("-xzf").arg("-C").arg(dir))?;
        let exe = dir.join("sigil");
        if !exe.symlink_metadata()?.is_file() {
            return Err("invalid sigil file".into());
        }
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
        Ok(exe)
    } else {
        output(
            Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(&archive)
                .arg(dir),
        )?;
        let app = dir.join("Sigil.app");
        check_bundle_id(&app)?;
        check_plist(&app, "CFBundleExecutable", "sigil")?;
        let executable = app.join("Contents/MacOS/sigil").symlink_metadata()?;
        if !executable.is_file() || executable.permissions().mode() & 0o111 == 0 {
            return Err("Invalid Sigil executable in the app bundle".into());
        }
        check_plist(&app, "CFBundleShortVersionString", &version.to_string())?;
        Ok(app)
    }
}

pub(super) fn check_bundle_id(app: &Path) -> io::Result<()> {
    check_plist(app, "CFBundleIdentifier", "com.mholtzscher.sigil")
}

fn check_plist(app: &Path, field: &str, expected: &str) -> io::Result<()> {
    let value = output(
        Command::new("/usr/bin/plutil")
            .args(["-extract", field, "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist")),
    )?;
    if value.strip_suffix(b"\n").unwrap_or(&value) != expected.as_bytes() {
        return Err(io::Error::other(format!(
            "The app has an unexpected {field}"
        )));
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn bundle_temp(parent: &Path) -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(".Sigil-update-")
        .tempdir_in(parent)
}
