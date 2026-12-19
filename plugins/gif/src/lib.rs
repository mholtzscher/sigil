//! Klipy GIF search for Sigil.
mod provider;
#[cfg(test)]
mod reload_props;
#[cfg(test)]
mod schema_props;
mod storage;
#[cfg(test)]
mod tests;
mod view;
pub use provider::{GifItem, Page, Provider};
use serde::{Deserialize, Serialize};
use sigil_core::*;
use std::{
    collections::{HashSet, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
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

impl ContentFilter {
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// Controls for the GIF settings page, in display order.
pub fn settings_schema() -> settings::SettingsSchema {
    use settings::{FieldKind, SettingField, SettingValue, SettingsSchema};
    let defaults = Settings::default();
    SettingsSchema {
        fields: vec![
            SettingField {
                key: "api_key".into(),
                label: "Klipy API key".into(),
                help: "Store the key in the OS keychain, or leave it empty to use your config or KLIPY_API_KEY.".into(),
                kind: FieldKind::Secret { account: "gif.api_key".into() },
                default: SettingValue::String(String::new()),
            },
            SettingField {
                key: "content_filter".into(),
                label: "Content filter".into(),
                help: "Choose how strictly Klipy filters search results.".into(),
                kind: FieldKind::Choice(
                    ["Off", "Low", "Medium", "High"].into_iter()
                        .map(|label| (label.to_ascii_lowercase(), label.into())).collect()
                ),
                default: SettingValue::String(defaults.content_filter.as_str().into()),
            },
            SettingField {
                key: "locale".into(),
                label: "Locale".into(),
                help: "Enter a two-letter code such as US or leave empty for Klipy’s default.".into(),
                kind: FieldKind::Validated { check: check_locale },
                default: SettingValue::String(String::new()),
            },
            SettingField {
                key: "cache_max_mb".into(),
                label: "GIF cache size (MiB)".into(),
                help: "Limit disk space for downloaded GIFs. GIFs larger than this limit cannot be copied or pasted.".into(),
                kind: FieldKind::Number {min:0.0,max:i64::MAX as f64,integer:true},
                default: SettingValue::Integer(defaults.cache_max_mb as i64),
            },
        ]
    }
}

/// Configuration for `[plugins.gif]`.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Klipy app key. The real provider falls back to KLIPY_API_KEY.
    #[serde(deserialize_with = "optional_text")]
    pub api_key: Option<String>,
    /// Search content filtering level.
    pub content_filter: ContentFilter,
    /// Two-letter locale sent to Klipy.
    #[serde(deserialize_with = "locale")]
    pub locale: Option<String>,
    /// Disk cache budget in MiB.
    pub cache_max_mb: u64,
}
fn optional_text<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.filter(|s| !s.is_empty()))
}
fn locale<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let value = optional_text(deserializer)?;
    if let Some(code) = &value {
        check_locale(code).map_err(serde::de::Error::custom)?;
    }
    Ok(value)
}
fn check_locale(code: &str) -> Result<(), String> {
    if code.is_empty() || (code.len() == 2 && code.bytes().all(|c| c.is_ascii_alphabetic())) {
        Ok(())
    } else {
        Err("Enter two ASCII letters for the locale or leave it empty.".into())
    }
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
    stopped: AtomicBool,
    enabled: bool,
    provider: Arc<dyn Provider>,
    cache: PathBuf,
    budget: u64,
    customer: OnceLock<String>,
    disk: OnceLock<Arc<Mutex<()>>>,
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
impl Shared {
    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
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
            .map(|d| d.join("sigil/gifs"))
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("sigil-{}", uuid::Uuid::new_v4()))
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
            stopped: AtomicBool::new(false),
            enabled: settings.api_key.is_some_and(|s| !s.trim().is_empty()),
            provider,
            cache: cache_dir,
            budget: settings.cache_max_mb.saturating_mul(MIB as u64),
            customer: OnceLock::new(),
            disk: OnceLock::new(),
            results: Mutex::default(),
            previews: Mutex::default(),
        }))
    }
}
impl Plugin for Gif {
    fn start(&self, host: Host) {
        let shared = self.0.clone();
        host.spawn(move || shared.enforce_budget());
    }
    fn stop(&self) {
        // Host timers cannot be unscheduled. Workers check this before starting
        // and after blocking I/O so a replaced instance cannot publish results.
        self.0.stopped.store(true, Ordering::Release);
        // Wait out any writer that already passed its stopped check. Workers
        // that haven't initialized the lock yet will see the flag under it.
        if let Some(disk) = self.0.disk.get() {
            drop(disk.lock().unwrap_or_else(|e| e.into_inner()));
        }
        self.0
            .previews
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear_queue();
    }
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
