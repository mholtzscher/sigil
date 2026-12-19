use super::feed::Target;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use sha2::{Digest, Sha256};

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    NoReleaseKey,
    InvalidKey,
    Size,
    Hash,
    Signature,
}
impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoReleaseKey => "This build has no release verification key",
            Self::InvalidKey => "This build has an invalid release verification key",
            Self::Size => "The download size does not match",
            Self::Hash => "The download checksum does not match",
            Self::Signature => "The update signature is invalid",
        })
    }
}
impl std::error::Error for VerifyError {}

pub fn message(target_key: &str, version: &Version, sha256: &str) -> Vec<u8> {
    format!("sigil.update.v1\n{target_key}\n{version}\n{sha256}\n").into_bytes()
}

pub fn verify(
    bytes: &[u8],
    target_key: &str,
    version: &Version,
    t: &Target,
) -> Result<(), VerifyError> {
    let key = include_bytes!("release-key.bin");
    if key == &[0; 32] {
        return Err(VerifyError::NoReleaseKey);
    }
    verify_with(
        &VerifyingKey::from_bytes(key).map_err(|_| VerifyError::InvalidKey)?,
        bytes,
        target_key,
        version,
        t,
    )
}

pub fn verify_with(
    key: &VerifyingKey,
    bytes: &[u8],
    target_key: &str,
    version: &Version,
    t: &Target,
) -> Result<(), VerifyError> {
    if bytes.len() as u64 != t.size {
        return Err(VerifyError::Size);
    }
    if format!("{:x}", Sha256::digest(bytes)) != t.sha256 {
        return Err(VerifyError::Hash);
    }
    let raw = STANDARD
        .decode(&t.signature)
        .map_err(|_| VerifyError::Signature)?;
    let sig = Signature::from_slice(&raw).map_err(|_| VerifyError::Signature)?;
    key.verify_strict(&message(target_key, version, &t.sha256), &sig)
        .map_err(|_| VerifyError::Signature)
}
