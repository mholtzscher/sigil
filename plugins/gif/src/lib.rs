//! Klipy GIF search for the launcher.
mod provider;
mod storage;
#[cfg(test)]
mod tests;
mod view;
use launcher_core::*;
pub use provider::{GifItem, Page, Provider};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

const MIB: usize = 1024 * 1024;
const LIMIT: usize = 25 * MIB;

/// Klipy search filtering level.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ContentFilter {
    /// Disable filtering.
    Off,
    /// Light filtering.
    Low,
    /// Standard filtering.
    #[default]
    Medium,
    /// Strict filtering.
    High,
}

/// Configuration for `[plugins.gif]`.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Klipy app key. The real provider falls back to KLIPY_API_KEY.
    pub api_key: Option<String>,
    /// Search content filtering level.
    pub content_filter: ContentFilter,
    /// Two-letter locale sent to Klipy.
    #[serde(deserialize_with = "locale")]
    pub locale: Option<String>,
    /// Disk cache budget in MiB.
    pub cache_max_mb: u64,
}
fn locale<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    if let Some(code) = &value
        && (code.len() != 2 || !code.bytes().all(|c| c.is_ascii_alphabetic()))
    {
        return Err(serde::de::Error::custom(
            "expected an ISO alpha-2 locale (two ASCII letters)",
        ));
    }
    Ok(value)
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            api_key: None,
            content_filter: ContentFilter::Medium,
            locale: None,
            cache_max_mb: 200,
        }
    }
}

/// GIF grid plugin.
pub struct Gif(Arc<Shared>);
struct Shared {
    enabled: bool,
    provider: Arc<dyn Provider>,
    cache: PathBuf,
    budget: u64,
    customer: OnceLock<String>,
    disk: Mutex<()>,
    results: Mutex<VecDeque<(String, Results)>>,
    previews: Mutex<view::Previews>,
}
#[derive(Clone, Default)]
struct Results {
    items: Vec<GifItem>,
    next: Option<u32>,
    // Preserve a stalled page across query cache hits.
    show_more: bool,
}
fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}
impl Settings {
    fn resolve_key(&mut self, lookup: impl FnOnce(&str) -> Option<String>) {
        if self.api_key.as_deref().is_none_or(|s| s.trim().is_empty()) {
            self.api_key = lookup("KLIPY_API_KEY");
        }
    }
}
impl Gif {
    /// Use Klipy and the platform cache directory.
    pub fn new(mut settings: Settings) -> Self {
        settings.resolve_key(|key| std::env::var(key).ok());
        let cache = dirs::cache_dir()
            .map(|d| d.join("launcher/gifs"))
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("launcher-{}", uuid::Uuid::new_v4()))
            });
        let provider = Arc::new(provider::Klipy::new(settings.clone()));
        Self::with_provider(settings, provider, cache)
    }
    /// Inject a provider and dedicated GIF cache directory. A nonempty key enables requests.
    pub fn with_provider(
        settings: Settings,
        provider: Arc<dyn Provider>,
        cache_dir: PathBuf,
    ) -> Self {
        Self(Arc::new(Shared {
            enabled: settings.api_key.is_some_and(|s| !s.trim().is_empty()),
            provider,
            cache: cache_dir,
            budget: settings.cache_max_mb.saturating_mul(MIB as u64),
            customer: OnceLock::new(),
            disk: Mutex::new(()),
            results: Mutex::default(),
            previews: Mutex::default(),
        }))
    }
}
impl Plugin for Gif {
    fn manifest(&self) -> Manifest {
        Manifest::new("gif", "GIFs")
            .command(Command::view("search", "Search GIFs").icon(Icon::Symbol("gif")))
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        (cmd.0 == "search").then(|| view::grid(self.0.clone(), host, ""))
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        let Some((prefix, terms)) = q.as_str().split_once(' ') else {
            return vec![];
        };
        let terms = terms.trim();
        if !prefix.eq_ignore_ascii_case("gif") || terms.is_empty() {
            return vec![];
        }
        vec![
            Item::new(
                "suggest",
                format!("Search GIFs for “{terms}”"),
                Action::new("Search GIFs", Payload(terms.into())),
            )
            .icon(Icon::Symbol("gif")),
        ]
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        Outcome::Push(view::grid(self.0.clone(), host.clone(), &p.0))
    }
}

#[cfg(test)]
mod props;
