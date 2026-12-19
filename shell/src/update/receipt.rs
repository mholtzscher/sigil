use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Receipt(PathBuf);

impl Receipt {
    pub fn root(&self) -> &Path {
        &self.0
    }

    #[cfg(any(target_os = "macos", test))]
    pub(super) fn bundle(&self, current_exe: &Path) -> Option<PathBuf> {
        let root = self.root().canonicalize().ok()?;
        let exe = current_exe.canonicalize().ok()?;
        if root.extension()? != "app"
            || exe != root.join("Contents/MacOS/sigil")
            || !exe.is_file()
            || exe
                .components()
                .any(|c| c.as_os_str() == "AppTranslocation")
        {
            return None;
        }
        Some(root)
    }
}

pub fn read(data_dir: &Path) -> Option<Receipt> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Record {
        schema: u32,
        method: String,
        root: PathBuf,
    }
    let bytes = fs::read(data_dir.join("install.json")).ok()?;
    // Deserialize directly from bytes so duplicate fields remain errors.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    (record.schema == 1
        && record.method == "script"
        && record.root.is_absolute()
        && !record.root.as_os_str().as_encoded_bytes().contains(&0))
    .then_some(Receipt(record.root))
}
