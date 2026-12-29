mod crypto;
mod view;

pub use crypto::passphrase_record;
pub use view::{compose_with_query, fixture, from_history};

/// Default SSH private key path for encrypted-text decryption.
pub const DEFAULT_KEY_PATH: &str = "~/.ssh/id_ed25519";

/// Read-only source of the configured SSH key path and any stored passphrase
/// record (see [`passphrase_record`]). Implementations must not write to a
/// vault; the shell supplies passphrases only on worker callbacks.
pub trait KeySource: Send + Sync {
    fn key_path(&self) -> String;
    fn stored_passphrase(&self) -> Option<zeroize::Zeroizing<String>> {
        None
    }
}

impl KeySource for String {
    fn key_path(&self) -> String {
        if self.is_empty() {
            DEFAULT_KEY_PATH.into()
        } else {
            self.clone()
        }
    }
}

/// True only for complete age armor: trimmed BEGIN and END marker lines
/// with a nonempty body between them. Partial or junk-prefixed text is
/// not armor. Handles LF and CRLF line endings.
pub fn is_armored(text: &str) -> bool {
    let mut lines = text.trim().lines().map(str::trim);
    lines.next() == Some("-----BEGIN AGE ENCRYPTED FILE-----")
        && lines.next_back() == Some("-----END AGE ENCRYPTED FILE-----")
        && lines.any(|line| !line.is_empty())
}
