// Adapted from anomalyco/hex (MIT, Copyright (c) 2026 Christopher Langton)
use super::receipt::Receipt;
use std::{
    ffi::{CString, c_char, c_int, c_uint},
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

unsafe extern "C" {
    fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    fn access(path: *const c_char, mode: c_int) -> c_int;
}
const RENAME_SWAP: c_uint = 2;
const W_OK: c_int = 2;

pub fn self_update_root(receipt: &Receipt, current_exe: &Path) -> Option<PathBuf> {
    let root = receipt.bundle(current_exe)?;
    super::stage::check_bundle_id(&root).ok()?;
    let parent = CString::new(root.parent()?.as_os_str().as_bytes()).ok()?;
    // SAFETY: parent is a live NUL-terminated path.
    (unsafe { access(parent.as_ptr(), W_OK) } == 0).then_some(root)
}

pub fn install(staged_app: &Path, installed_app: &Path) -> io::Result<()> {
    let parent = installed_app
        .parent()
        .ok_or_else(|| io::Error::other("missing bundle parent"))?;
    // After the swap the temporary directory owns the old bundle.
    let temp = super::stage::bundle_temp(parent)?;
    let new = temp.path().join("Sigil.app");
    let from = CString::new(new.as_os_str().as_bytes())?;
    let to = CString::new(installed_app.as_os_str().as_bytes())?;

    if !Command::new("/usr/bin/ditto")
        .arg(staged_app)
        .arg(&new)
        .status()?
        .success()
    {
        return Err(io::Error::other("bundle copy failed"));
    }
    // SAFETY: both pointers remain valid NUL-terminated paths throughout the swap.
    if unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn relaunch_after_exit(installed_app: &Path) -> io::Result<()> {
    // The `--args` marker tells the new process to stay quiet (no env changes).
    let script = format!(
        r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open "$2" --args {}"#,
        crate::os::launch::UPDATE_RELAUNCH_ARG
    );
    Command::new("/bin/sh")
        .arg("-c")
        .arg(&script)
        .arg("sh")
        .arg(std::process::id().to_string())
        .arg(installed_app)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}
