use super::{
    feed::{self, Channel, Target},
    verify,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use semver::Version;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, process::Command};

pub const KEY: &str = "linux-x64";
pub const DATA: &[u8] = b"artifact";
pub fn manifest() -> Value {
    json!({"schema":1,"app":"sigil","channel":"stable","release":{
    "version":"0.3.0","published_at":"2026-12-18T00:00:00Z",
    "notes_url":"https://github.com/mholtzscher/sigil/releases/tag/v0.3.0",
    "targets":{(KEY):{"url":"https://github.com/mholtzscher/sigil/releases/download/v0.3.0/file",
    "size":DATA.len(),"sha256":format!("{:x}",Sha256::digest(DATA)),"signature":STANDARD.encode([0;64])}}
    }})
}
pub fn parse(value: &Value) -> feed::Feed {
    feed::parse(value.to_string().as_bytes(), Channel::Stable).unwrap()
}
pub fn target() -> Target {
    parse(&manifest()).release.targets.remove(KEY).unwrap()
}

pub fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

pub fn signed_target(bytes: &[u8], target_key: &str, version: &Version) -> Target {
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let message = verify::message(target_key, version, &sha256);
    Target {
        size: bytes.len() as u64,
        sha256,
        signature: STANDARD.encode(signing_key().sign(&message).to_bytes()),
        ..target()
    }
}

pub fn linux_tar_gz(contents: &[u8]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("sigil"), contents).unwrap();
    let archive = Command::new("tar")
        .current_dir(dir.path())
        .env_remove("TAR_OPTIONS")
        .args(["-czf", "-", "sigil"])
        .output()
        .unwrap();
    assert!(archive.status.success());
    archive.stdout
}
