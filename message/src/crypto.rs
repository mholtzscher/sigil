use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use age::secrecy::SecretString;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

pub(crate) struct Recipient {
    pub(crate) login: String,
    pub(crate) fingerprints: Vec<String>,
    pub(crate) keys: Vec<age::ssh::Recipient>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DecryptError {
    PassphraseRequired,
    WrongPassphrase,
    Failed(&'static str),
}

#[cfg(test)]
mod tests;

const MAX_RESPONSE_BYTES: u64 = 128 * 1024;
const MAX_KEYS: usize = 100;
const MAX_KEY_LINES: usize = 1_000;
const MAX_KEY_FILE_BYTES: u64 = 256 * 1024;
pub(crate) const MAX_ARMOR_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_PLAINTEXT_BYTES: usize = 1024 * 1024;
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn lookup(login: &str) -> Result<Recipient, &'static str> {
    let login = valid_login(login)?;
    let url = format!("https://github.com/{login}.keys");
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(LOOKUP_TIMEOUT))
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut response = match agent.get(&url).header("Accept", "text/plain").call() {
        Ok(response) => response,
        Err(ureq::Error::TooManyRedirects | ureq::Error::RedirectFailed) => {
            return Err("GitHub returned an unexpected response");
        }
        Err(_) => return Err("Couldn't reach GitHub to fetch SSH keys"),
    };
    match response.status().as_u16() {
        200 => {}
        404 => return Err("No public SSH keys found for that GitHub user"),
        _ => return Err("GitHub returned an unexpected response"),
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_vec()
        .map_err(|err| match err {
            ureq::Error::BodyExceedsLimit(_) => "GitHub returned too many SSH keys",
            _ => "Couldn't reach GitHub to fetch SSH keys",
        })?;
    let body = String::from_utf8(bytes).map_err(|_| "GitHub returned an unexpected response")?;
    parse_recipient_keys(login, &body)
}

pub(crate) fn encrypt(recipient: &Recipient, plaintext: &str) -> Result<String, &'static str> {
    if recipient.keys.is_empty() {
        return Err("No SSH keys to encrypt to");
    }
    let encryptor = age::Encryptor::with_recipients(
        recipient.keys.iter().map(|key| key as &dyn age::Recipient),
    )
    .map_err(|_| "Couldn't encrypt that text")?;
    let mut armored = Vec::new();
    let mut writer = encryptor
        .wrap_output(
            age::armor::ArmoredWriter::wrap_output(&mut armored, age::armor::Format::AsciiArmor)
                .map_err(|_| "Couldn't encrypt that text")?,
        )
        .map_err(|_| "Couldn't encrypt that text")?;
    writer
        .write_all(plaintext.as_bytes())
        .map_err(|_| "Couldn't encrypt that text")?;
    writer
        .finish()
        .and_then(|writer| writer.finish())
        .map_err(|_| "Couldn't encrypt that text")?;
    String::from_utf8(armored).map_err(|_| "Couldn't encrypt that text")
}

struct LoadedKey {
    digest: String,
    identity: age::ssh::Identity,
}

/// Read and parse the key at `path` once, retaining only a digest of its
/// exact bytes alongside the parsed identity. The raw bytes are zeroized
/// when this returns.
fn load_key(path: &str) -> Result<LoadedKey, &'static str> {
    let key_path = expand_tilde(
        path,
        std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .as_deref()
            .map(Path::new),
    )?;
    let bytes = read_key_bytes(&key_path)?;
    let digest = format!("{:x}", Sha256::digest(&*bytes));
    let parsed = age::ssh::Identity::from_buffer(BufReader::new(Cursor::new(&*bytes)), None)
        .map_err(|_| "That file isn't a readable SSH private key")?;
    if let age::ssh::Identity::Unsupported(unsupported) = &parsed {
        return Err(match unsupported {
            age::ssh::UnsupportedKey::EncryptedPem => {
                "That SSH key uses an old encrypted PEM format; convert it with ssh-keygen -o -p"
            }
            age::ssh::UnsupportedKey::EncryptedSsh(_) => {
                "That SSH key's encryption isn't supported; save a new key with ssh-keygen"
            }
            age::ssh::UnsupportedKey::Hardware(_) | age::ssh::UnsupportedKey::Type(_) => {
                "That SSH key type isn't supported; use an RSA or Ed25519 key"
            }
        });
    }
    Ok(LoadedKey {
        digest,
        identity: parsed,
    })
}

/// Extract the passphrase from a record made by [`passphrase_record`] when
/// its digest line binds it to exactly these key bytes.
fn record_passphrase<'a>(record: &'a str, digest: &str) -> Option<&'a str> {
    let (line, rest) = record.split_once('\n')?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    (line == digest).then_some(rest)
}

/// For an explicit Settings save only: verify the key at `path` is
/// encrypted and `passphrase` unlocks it, then return an opaque record
/// holding only the SHA256 digest of the exact key bytes and the
/// passphrase, separated by one newline. No key material is included.
pub fn passphrase_record(path: &str, passphrase: &str) -> Result<Zeroizing<String>, &'static str> {
    let loaded = load_key(path)?;
    let digest = loaded.digest;
    match loaded.identity {
        age::ssh::Identity::Encrypted(encrypted) => {
            match encrypted.decrypt(SecretString::from(passphrase.to_owned())) {
                Ok(_unlocked) => Ok(Zeroizing::new(format!("{digest}\n{passphrase}"))),
                Err(_) => Err("That passphrase doesn't unlock this SSH key"),
            }
        }
        _ => Err("That SSH key isn't encrypted"),
    }
}

#[cfg(test)]
pub(crate) fn decrypt(
    armor: &str,
    path: &str,
    passphrase: Option<&str>,
) -> Result<String, DecryptError> {
    decrypt_with_keys(armor, path, passphrase, &String::new())
}

pub(crate) fn decrypt_with_keys(
    armor: &str,
    path: &str,
    passphrase: Option<&str>,
    keys: &dyn crate::KeySource,
) -> Result<String, DecryptError> {
    if armor.len() > MAX_ARMOR_BYTES {
        return Err(DecryptError::Failed("Encrypted text is too large"));
    }
    // Pasted armor may carry surrounding whitespace; trim only the transport.
    let armor = armor.trim();
    // Parse only the header before key access; the payload is authenticated
    // later, during decrypt, so malformed headers never touch the filesystem.
    let decryptor = age::Decryptor::new_buffered(age::armor::ArmoredReader::new(armor.as_bytes()))
        .map_err(age_decrypt_error)?;
    let loaded = load_key(path).map_err(DecryptError::Failed)?;
    let LoadedKey { digest, identity } = loaded;
    let identity = match identity {
        age::ssh::Identity::Encrypted(encrypted) => {
            if let Some(passphrase) = passphrase {
                match encrypted.decrypt(SecretString::from(passphrase.to_owned())) {
                    Ok(unencrypted) => age::ssh::Identity::from(unencrypted),
                    Err(_) => return Err(DecryptError::WrongPassphrase),
                }
            } else {
                // Only now, with no typed passphrase, consult the stored
                // record. A stale, malformed or wrong stored passphrase
                // asks again rather than reporting a wrong passphrase.
                let record = keys
                    .stored_passphrase()
                    .ok_or(DecryptError::PassphraseRequired)?;
                let stored =
                    record_passphrase(&record, &digest).ok_or(DecryptError::PassphraseRequired)?;
                match encrypted.decrypt(SecretString::from(stored.to_owned())) {
                    Ok(unencrypted) => age::ssh::Identity::from(unencrypted),
                    Err(_) => return Err(DecryptError::PassphraseRequired),
                }
            }
        }
        other => other,
    };
    let reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(age_decrypt_error)?;
    let mut plaintext = Vec::new();
    reader
        .take(MAX_PLAINTEXT_BYTES as u64 + 1)
        .read_to_end(&mut plaintext)
        .map_err(|_| DecryptError::Failed("Couldn't decrypt that text; it may be corrupted"))?;
    if plaintext.len() > MAX_PLAINTEXT_BYTES {
        plaintext.zeroize();
        return Err(DecryptError::Failed("Decrypted text is larger than 1 MiB"));
    }
    String::from_utf8(plaintext).map_err(|err| {
        let mut bytes = err.into_bytes();
        bytes.zeroize();
        DecryptError::Failed("Decrypted text isn't UTF-8 text")
    })
}

fn age_decrypt_error(err: age::DecryptError) -> DecryptError {
    match err {
        age::DecryptError::NoMatchingKeys => DecryptError::Failed(
            "This SSH key doesn't match the encrypted text; choose the key it was encrypted to",
        ),
        age::DecryptError::KeyDecryptionFailed => DecryptError::WrongPassphrase,
        age::DecryptError::InvalidHeader
        | age::DecryptError::InvalidMac
        | age::DecryptError::UnknownFormat
        | age::DecryptError::Io(_) => {
            DecryptError::Failed("That doesn't look like age-encrypted text")
        }
        age::DecryptError::ExcessiveWork { .. } => {
            DecryptError::Failed("That encrypted text needs too much work to decrypt")
        }
        _ => DecryptError::Failed("Couldn't decrypt that text; it may be corrupted"),
    }
}

fn read_key_bytes(path: &Path) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let metadata = std::fs::metadata(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            "SSH key file not found; check the path and try again"
        } else {
            "Couldn't read the SSH key file; check the path and try again"
        }
    })?;
    if !metadata.is_file() {
        return Err("That SSH key path isn't a file");
    }
    if metadata.len() > MAX_KEY_FILE_BYTES {
        return Err("That SSH key file is too large");
    }
    let file = File::open(path)
        .map_err(|_| "Couldn't read the SSH key file; check the path and try again")?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_KEY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn't read the SSH key file; check the path and try again")?;
    if bytes.len() as u64 > MAX_KEY_FILE_BYTES {
        return Err("That SSH key file is too large");
    }
    Ok(bytes)
}

fn expand_tilde(path: &str, home: Option<&Path>) -> Result<PathBuf, &'static str> {
    if path.is_empty() {
        return Err("Choose an SSH key file");
    }
    if path == "~" || path.starts_with("~/") {
        let home = home.ok_or("Couldn't find your home directory to expand that path")?;
        return Ok(match path.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => home.to_path_buf(),
        });
    }
    if path.starts_with('~') {
        return Err("Paths like ~user aren't supported; use ~/... or a full path");
    }
    Ok(PathBuf::from(path))
}

pub(crate) fn valid_login(input: &str) -> Result<String, &'static str> {
    let trimmed = input.trim();
    let login = trimmed.strip_prefix('@').unwrap_or(trimmed);
    if login.is_empty()
        || login.len() > 39
        || !login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || login.starts_with('-')
        || login.ends_with('-')
        || login.contains("--")
    {
        return Err("That isn't a valid GitHub username");
    }
    Ok(login.to_owned())
}

fn parse_recipient_keys(login: String, body: &str) -> Result<Recipient, &'static str> {
    if body.len() as u64 > MAX_RESPONSE_BYTES {
        return Err("GitHub returned too many SSH keys");
    }
    let mut keys = Vec::new();
    let mut fingerprints = Vec::new();
    let mut seen = HashSet::new();
    let mut lines = 0usize;
    for line in body.lines() {
        if line.trim().is_empty() {
            continue;
        }
        lines += 1;
        if lines > MAX_KEY_LINES {
            return Err("GitHub returned too many SSH keys");
        }
        let Some((key, fingerprint)) = supported_key(line) else {
            continue;
        };
        if seen.insert(fingerprint.clone()) {
            keys.push(key);
            fingerprints.push(fingerprint);
            if keys.len() > MAX_KEYS {
                return Err("GitHub returned too many SSH keys");
            }
        }
    }
    if keys.is_empty() {
        return Err(if lines == 0 {
            "No public SSH keys found for that GitHub user"
        } else {
            "No supported SSH keys found. Use an RSA or Ed25519 key."
        });
    }
    Ok(Recipient {
        login,
        fingerprints,
        keys,
    })
}

fn supported_key(line: &str) -> Option<(age::ssh::Recipient, String)> {
    let mut fields = line.split_whitespace();
    let key_type = fields.next()?;
    let blob = fields.next()?;
    if key_type != "ssh-rsa" && key_type != "ssh-ed25519" {
        return None;
    }
    let key: age::ssh::Recipient = format!("{key_type} {blob}").parse().ok()?;
    let canonical_blob = key.to_string().split_whitespace().nth(1)?.to_owned();
    let decoded = STANDARD.decode(&canonical_blob).ok()?;
    Some((key, fingerprint(&decoded)))
}

fn fingerprint(blob: &[u8]) -> String {
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob)))
}
