//! Serialized, format-preserving edits of the shared launcher configuration.
use crate::write_atomic;
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};
use toml_edit::DocumentMut;

/// Failure before committing an edit. Parse errors omit source text to avoid leaking secrets.
#[derive(Debug)]
pub enum ConfigEditError {
    /// File or directory operation failed.
    Io(io::Error),
    /// Existing configuration is invalid TOML.
    Parse,
    /// The caller declined the edit with a displayable message.
    Edit(String),
    /// Another writer changed the file while the edit was prepared.
    Changed,
    /// The edited document could not be parsed as TOML.
    InvalidOutput,
}

impl From<io::Error> for ConfigEditError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl std::error::Error for ConfigEditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Io(e) = self {
            Some(e)
        } else {
            None
        }
    }
}
impl fmt::Display for ConfigEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "Cannot update config.toml: {e}"),
            Self::Parse => f.write_str("Invalid TOML in config.toml"),
            Self::Edit(message) => f.write_str(message),
            Self::Changed => f.write_str("config.toml changed on disk — try again"),
            Self::InvalidOutput => {
                f.write_str("Cannot update config.toml: invalid TOML after editing")
            }
        }
    }
}

fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

// Stage privately so the replacement has its final permissions before it is visible.
fn staging_dir(parent: &Path) -> io::Result<PathBuf> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    for i in 0u64.. {
        let dir = parent.join(format!(".launcher-config-{}-{i}", std::process::id()));
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("Cannot allocate staging directory"))
}

/// Edit the latest document under a process-wide lock. Run on a worker and
/// avoid recursive edits. Return an error from the closure to cancel the edit.
/// Leaves byte-identical files untouched. Preserves existing permissions, line endings and terminal newline policy.
/// Creates missing files with mode 0600 on Unix. Re-parses before atomic replacement.
pub fn edit(
    path: &Path,
    f: impl FnOnce(&mut DocumentMut) -> Result<(), String>,
) -> Result<(), ConfigEditError> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = match path.canonicalize() {
        Ok(target) => target,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => path.to_owned(),
        Err(e) => return Err(e.into()),
    };
    let original = read(&path)?;
    let text = original.as_deref().unwrap_or_default();
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|_| ConfigEditError::Parse)?;
    f(&mut doc).map_err(ConfigEditError::Edit)?;
    let newline = if text
        .split_once('\n')
        .is_some_and(|(line, _)| line.ends_with('\r'))
    {
        "\r\n"
    } else {
        "\n"
    };
    let mut output = doc.to_string().lines().collect::<Vec<_>>().join(newline);
    if original.is_none() || text.ends_with('\n') {
        output.push_str(newline);
    } else {
        output.truncate(output.trim_end_matches(['\r', '\n']).len());
    }
    if original.as_deref() == Some(output.as_str()) {
        // A no-op must still report concurrent changes to the caller.
        return if read(&path)? == original {
            Ok(())
        } else {
            Err(ConfigEditError::Changed)
        };
    }
    output
        .parse::<DocumentMut>()
        .map_err(|_| ConfigEditError::InvalidOutput)?;

    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing config directory"))?;
    fs::create_dir_all(parent)?;
    let stage = staging_dir(parent)?;
    let file = stage.join("config.toml");
    let result = (|| {
        write_atomic(&file, output.as_bytes())?;
        if read(&path)? != original {
            return Err(ConfigEditError::Changed);
        }
        if original.is_some() {
            fs::set_permissions(&file, fs::metadata(&path)?.permissions())?;
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
            }
        }
        fs::rename(&file, &path)?;
        Ok(())
    })();
    let _ = fs::remove_file(file);
    let _ = fs::remove_dir(stage);
    result
}
