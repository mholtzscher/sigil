// Adapted from anomalyco/hex (MIT, Copyright (c) 2026 Christopher Langton)
use base64::{Engine, engine::general_purpose::STANDARD};
use semver::Version;
use serde::Deserialize;
use std::collections::BTreeMap;

pub const STABLE_URL: &str =
    "https://github.com/mholtzscher/sigil/releases/latest/download/stable.json";
pub const DEV_URL: &str = "https://github.com/mholtzscher/sigil/releases/download/dev/dev.json";
const RELEASES: &str = "https://github.com/mholtzscher/sigil/releases/";
const DOWNLOAD: &str = "https://github.com/mholtzscher/sigil/releases/download/";
pub const MAX_SIZE: u64 = 256 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feed {
    pub schema: u32,
    pub app: String,
    pub channel: Channel,
    pub release: Release,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub version: Version,
    pub published_at: String,
    pub notes_url: String,
    pub targets: BTreeMap<String, Target>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub signature: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Dev,
}

#[derive(Debug)]
pub enum Offer {
    UpToDate,
    Newer {
        version: Version,
        target: Target,
        notes_url: String,
    },
}

pub type FeedError = std::io::Error;

fn valid_url(url: &str, prefix: &str) -> bool {
    let Some(path) = url.strip_prefix(prefix) else {
        return false;
    };
    !path.is_empty()
        && !url.contains(['?', '#', '\\'])
        && !path.as_bytes().windows(3).any(|escape| {
            escape.eq_ignore_ascii_case(b"%2f") || escape.eq_ignore_ascii_case(b"%5c")
        })
        && path.split('/').all(|segment| {
            let decoded = segment.replace("%2e", ".").replace("%2E", ".");
            !matches!(decoded.as_str(), "." | "..")
        })
        && url.parse::<ureq::http::Uri>().is_ok()
}

pub fn parse(bytes: &[u8], channel: Channel) -> Result<Feed, FeedError> {
    // Serde also accepts positional arrays for structs. Require named fields
    // at every level, then parse the original bytes to retain duplicate-field errors.
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    if !value.is_object()
        || !value["release"].is_object()
        || !value["release"]["targets"]
            .as_object()
            .is_some_and(|targets| targets.values().all(serde_json::Value::is_object))
    {
        return Err(FeedError::other("invalid Sigil feed structure"));
    }
    let feed: Feed = serde_json::from_slice(bytes)?;
    if feed.schema != 1
        || feed.app != "sigil"
        || feed.channel != channel
        || !valid_url(&feed.release.notes_url, RELEASES)
    {
        return Err(FeedError::other("invalid Sigil feed"));
    }
    for (key, t) in &feed.release.targets {
        if !matches!(key.as_str(), "macos-arm64" | "linux-x64")
            || !valid_url(&t.url, DOWNLOAD)
            || !(1..=MAX_SIZE).contains(&t.size)
            || t.sha256.len() != 64
            || !t
                .sha256
                .bytes()
                .all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
            || !STANDARD
                .decode(&t.signature)
                .is_ok_and(|sig| sig.len() == 64)
        {
            return Err(FeedError::other("invalid Sigil target"));
        }
    }
    Ok(feed)
}

pub fn select(feed: &Feed, running: &Version, target: &str) -> Offer {
    let release = &feed.release;
    if release.version.cmp_precedence(running).is_gt()
        && let Some(target) = release.targets.get(target)
    {
        return Offer::Newer {
            version: release.version.clone(),
            target: target.clone(),
            notes_url: release.notes_url.clone(),
        };
    }
    Offer::UpToDate
}

pub fn current_target() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("macos-arm64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x64")
    } else {
        None
    }
}
