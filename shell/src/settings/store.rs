//! Settings I/O. Native callers run these operations on the settings worker.
use super::*;
pub(super) use config_file::ConfigEditError as SaveError;
use sigil_core::{
    Plugin, config_file,
    settings::{set_value, validate},
};
use std::path::PathBuf;

pub(super) fn credential(raw: Secret) -> Option<Secret> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.len() == raw.len() {
        Some(raw)
    } else {
        Some(Secret::new(trimmed.to_owned()))
    }
}
pub(super) enum Change {
    Field(V),
    Set(Secret),
    Remove,
}
impl Change {
    pub fn completion(self) -> V {
        match self {
            Self::Field(v) => v,
            Self::Set(_) => V::Bool(true),
            Self::Remove => V::Bool(false),
        }
    }
}
use crate::theme::ThemeId;
use toml_edit::{Item, Table, TableLike};

pub(super) trait Vault: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<Secret>, String>;
    fn put(&self, account: &str, value: Option<&str>) -> Result<(), String>;
}

pub(super) struct Keychain;
const UNAVAILABLE: &str =
    "Keychain unavailable. Check access or use config.toml or KLIPY_API_KEY (GIFs only).";
pub(super) fn is_ssh_account(account: &str) -> bool {
    account == sigil_devtools::SSH_ACCOUNT
}
fn unavailable(account: &str) -> String {
    if is_ssh_account(account) {
        "Keychain unavailable.".into()
    } else {
        UNAVAILABLE.into()
    }
}
impl Vault for Keychain {
    fn get(&self, account: &str) -> Result<Option<Secret>, String> {
        let entry = keyring::Entry::new("sigil", account).map_err(|_| unavailable(account))?;
        match entry.get_password() {
            // SSH records bind the exact passphrase after a digest line; never trim them.
            Ok(key) if is_ssh_account(account) => Ok(Some(Secret::new(key))),
            Ok(key) => Ok(credential(Secret::new(key))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(unavailable(account)),
        }
    }
    fn put(&self, account: &str, value: Option<&str>) -> Result<(), String> {
        let entry = keyring::Entry::new("sigil", account).map_err(|_| unavailable(account))?;
        match value {
            Some(value) => entry.set_password(value).map_err(|_| unavailable(account)),
            None => match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(_) => Err(unavailable(account)),
            },
        }
    }
}

#[derive(Clone)]
pub(super) struct Store {
    pub path: Option<PathBuf>,
    pub vault: Arc<dyn Vault>,
}

impl sigil_message::KeySource for Store {
    fn key_path(&self) -> String {
        let configured = self
            .read()
            .ok()
            .and_then(|(config, _)| config.devtools.map(|devtools| devtools.ssh_key_path))
            .unwrap_or_default();
        sigil_message::KeySource::key_path(&configured)
    }

    #[cfg(target_os = "macos")]
    fn stored_passphrase(&self) -> Option<Secret> {
        self.vault.get(sigil_devtools::SSH_ACCOUNT).ok().flatten()
    }
}

pub(super) fn schema(id: &str) -> SettingsSchema {
    if id == "updates" {
        return updates_schema();
    }
    let mut schema = match id {
        "aws" => sigil_aws::settings_schema(),
        "clipboard" => sigil_clipboard::settings_schema(),
        "devtools" => sigil_devtools::settings_schema(),
        "emoji" => sigil_emoji::settings_schema(),
        "gif" => sigil_gif::settings_schema(),
        "github" => sigil_github::settings_schema(),
        "quicklinks" => sigil_quicklinks::settings_schema(),
        "scripts" => sigil_scripts::settings_schema(),
        _ => SettingsSchema::default(),
    };
    schema.fields.insert(
        0,
        SettingField {
            key: "enabled".into(),
            label: "Enabled".into(),
            help: if id == "calendar" {
                "Show current meetings and calls starting in the next 30 minutes from all accounts synced with Apple Calendar.".into()
            } else { String::new() },
            kind: K::Toggle,
            default: V::Bool(id != "calendar"),
        },
    );
    if id == "calendar" {
        let options = crate::config::CALENDAR_REMINDER_OPTIONS;
        schema.fields.push(SettingField {
            key: "reminder_seconds".into(),
            label: "Meeting reminder".into(),
            help: "Show a reminder before a meeting starts.".into(),
            kind: K::Choice(
                options
                    .iter()
                    .map(|&(v, l, _)| (v.into(), l.into()))
                    .collect(),
            ),
            default: V::String("60".into()),
        });
    }
    schema
}

fn updates_schema() -> SettingsSchema {
    use crate::update::feed::Channel;
    let defaults = crate::config::UpdateSettings::default();
    let channel = match defaults.channel {
        Channel::Stable => "stable",
        Channel::Dev => "dev",
    };
    SettingsSchema {
        fields: vec![
            SettingField {
                key: "channel".into(),
                label: "Release channel".into(),
                help: concat!(
                    "Dev builds come from every push to main and may be unstable. ",
                    "Switching to Stable keeps your build until a newer stable release ships. ",
                    "Without the install script, you get a download link instead of automatic installation."
                )
                .into(),
                kind: K::Choice(vec![
                    ("stable".into(), "Stable".into()),
                    ("dev".into(), "Dev".into()),
                ]),
                default: V::String(channel.into()),
            },
            SettingField {
                key: "check".into(),
                label: "Check automatically".into(),
                help: concat!(
                    "Check hourly on Stable and every 10 minutes on Dev. ",
                    "Check for Updates still works when this is off. ",
                    "Sigil never checks in debug builds, on unsupported platforms, ",
                    "or with SIGIL_DISABLE_UPDATES=1."
                )
                .into(),
                kind: K::Toggle,
                default: V::Bool(defaults.check),
            },
        ],
    }
}

pub(super) fn broken(config: &Config, id: &str) -> Option<String> {
    config.section_errors.get(id).cloned()
}

// Keep a registry slot for a disabled plugin so a repaired section can replace it.
struct Disabled(&'static str);
impl Plugin for Disabled {
    fn manifest(&self) -> Manifest {
        Manifest::new(self.0, self.0)
    }
}

pub(super) fn secret(vault: &dyn Vault, id: &str) -> Result<Option<Secret>, String> {
    for field in schema(id).fields {
        if let K::Secret { account } = field.kind
            && !is_ssh_account(&account)
        {
            return vault.get(&account);
        }
    }
    Ok(None)
}

pub(super) fn github_settings(
    mut settings: sigil_github::Settings,
    token: Option<&str>,
) -> sigil_github::Settings {
    if let Some(token) = token {
        settings.token = Some(token.to_owned());
    }
    settings
}

pub(super) fn plugin(
    config: &mut Config,
    id: &'static str,
    secret: Option<&str>,
) -> Arc<dyn Plugin> {
    plugin_with_keys(config, id, secret, None)
}

pub(super) fn plugin_with_keys(
    config: &mut Config,
    id: &'static str,
    secret: Option<&str>,
    keys: Option<Arc<dyn sigil_message::KeySource>>,
) -> Arc<dyn Plugin> {
    if !config.enabled(id) {
        return Arc::new(Disabled(id));
    }
    match id {
        "calendar" => {
            let mut calendar =
                crate::calendar::Calendar::new(crate::calendar::provider(), Default::default());
            calendar.reminder_seconds = config.calendar_reminder_seconds;
            let calendar = Arc::new(calendar);
            config.calendar = Some(calendar.clone());
            return calendar;
        }
        "apps" => return Arc::new(crate::Apps::new(crate::AppRoots::platform_default())),
        "processes" => return Arc::new(crate::Processes::new()),
        "devtools" => {
            if let Some(settings) = config.devtools.take() {
                let devtools = crate::DevTools::new(settings);
                let devtools = match keys {
                    Some(keys) => devtools.with_message_keys(keys),
                    None => devtools,
                };
                return Arc::new(devtools);
            }
        }
        "clipboard" => {
            let settings = std::mem::take(&mut config.clipboard);
            let clipboard = match keys {
                Some(keys) => sigil_clipboard::Clipboard::with_message_keys(settings, keys),
                None => sigil_clipboard::Clipboard::new(settings),
            };
            return Arc::new(clipboard);
        }
        "gif" => {
            if let Some(mut settings) = config.gif.take() {
                if let Some(key) = secret {
                    settings.api_key = Some(key.to_owned());
                }
                // Gif::new applies KLIPY_API_KEY only when the injected/configured key is empty.
                return Arc::new(sigil_gif::Gif::new(settings));
            }
        }
        "github" => {
            // Desktop::new still needs the configured fallback after the initial build.
            if let Some(settings) = config.github.clone() {
                let settings = github_settings(settings, secret);
                return Arc::new(sigil_github::GitHub::new(settings));
            }
        }
        "aws" => {
            if let Some(settings) = config.aws.take() {
                return Arc::new(sigil_aws::Aws::new(settings));
            }
        }
        "scripts" => {
            if let Some(settings) = config.scripts.take() {
                return Arc::new(sigil_scripts::Scripts::new(settings));
            }
        }
        "emoji" => {
            if let Some(settings) = config.emoji.take() {
                return Arc::new(sigil_emoji::Emoji::new(settings));
            }
        }
        "quicklinks" => {
            if let Some(settings) = config.quicklinks.take() {
                return Arc::new(sigil_quicklinks::Quicklinks::new(
                    settings,
                    config.path.clone(),
                ));
            }
        }
        _ => {}
    }
    Arc::new(Disabled(id))
}

fn table<'a>(parent: &'a mut dyn TableLike, key: &str) -> Result<&'a mut dyn TableLike, String> {
    if !parent.contains_key(key) {
        parent.insert(key, Item::Table(Table::new()));
    }
    parent
        .get_mut(key)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| format!("Expected a table for {key}"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AppearanceEdit {
    Theme(ThemeId),
    Icons(Option<ThemeId>),
    Reset,
}

pub(super) struct Saved {
    pub calendar_changed: bool,
    pub calendar_prompt: bool,
    pub repaired: Option<toml::Table>,
    pub config: Config,
    pub replacement: Option<Arc<dyn Plugin>>,
    pub lookup_error: Option<String>,
}

impl Store {
    pub fn read(&self) -> Result<(Config, toml::Table), String> {
        let path = self
            .path
            .as_ref()
            .ok_or("Configuration folder unavailable")?;
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => return Err("Cannot read config.toml".into()),
        };
        let mut config = Config::parse(&text);
        config.path = self.path.clone();
        Ok((
            config,
            toml::from_str(&text).map_err(|_| "Invalid TOML in config.toml")?,
        ))
    }
    pub fn save(
        &self,
        page: &'static str,
        schema: &SettingsSchema,
        key: &str,
        change: &Change,
        manifests: &[Manifest],
    ) -> Result<Saved, SaveError> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| SaveError::Edit("Configuration folder unavailable".into()))?;

        let field = schema
            .fields
            .iter()
            .find(|f| f.key == key)
            .ok_or_else(|| SaveError::Edit("Unknown setting".into()))?;
        let placeholder = V::String(String::new());
        let value = match change {
            Change::Field(v) => v,
            _ => &placeholder,
        };
        validate(schema, key, value).map_err(SaveError::Edit)?;
        let ssh_secret = matches!(&field.kind, K::Secret { account } if is_ssh_account(account));
        let mut rollback = None;
        let unset = match (&field.kind, change) {
            (K::Secret { account }, Change::Set(_) | Change::Remove) => {
                let next = match change {
                    Change::Set(raw) if ssh_secret => {
                        if raw.is_empty() {
                            return Err(SaveError::Edit(EMPTY_PASSPHRASE.into()));
                        }
                        // Verify before any write; store only the bound record, never TOML.
                        let record = sigil_message::passphrase_record(
                            &sigil_message::KeySource::key_path(self),
                            raw.as_str(),
                        )
                        .map_err(|e| SaveError::Edit(e.to_string()))?;
                        Some(record)
                    }
                    Change::Set(raw) if raw.trim().is_empty() => {
                        return Err(SaveError::Edit(EMPTY_SECRET.into()));
                    }
                    Change::Set(raw) => Some(Secret::new(raw.trim().to_owned())),
                    _ => None,
                };
                let old = self.vault.get(account).map_err(SaveError::Edit)?;
                self.vault
                    .put(account, next.as_ref().map(|v| v.as_str()))
                    .map_err(SaveError::Edit)?;
                rollback = Some((account, old));
                next.is_none()
            }
            (K::Secret { .. }, _) => {
                return Err(SaveError::Edit("Use the credential editor".into()));
            }
            (K::Text | K::Validated { .. } | K::File, Change::Field(V::String(v))) => v.is_empty(),
            (K::List, Change::Field(V::List(v))) => v.is_empty(),
            (_, Change::Field(_)) => false,
            _ => return Err(SaveError::Edit("Invalid credential field".into())),
        };
        let plugin_page = !matches!(page, "general" | "hotkeys" | "updates");
        let mut staged = None;
        let mut repaired = None;
        let mut was_enabled = false;
        config_file::edit(path, |doc| {
            let current = Config::parse(&doc.to_string());
            was_enabled = current.enabled(page);
            if matches!(field.kind, K::Hotkey)
                && let V::String(accel) = value
            {
                check_shortcut(&current, manifests, key, accel)?;
            }
            let root = doc.as_table_mut();
            let section: &mut dyn TableLike = match page {
                "general" => root,
                "hotkeys" => {
                    if broken(&current, page).is_some() {
                        if let Some(table) =
                            root.get_mut("hotkeys").and_then(Item::as_table_like_mut)
                        {
                            let invalid: Vec<_> = table
                                .iter()
                                .filter(|(k, _)| !current.hotkeys.contains_key(*k))
                                .map(|(k, _)| k.to_owned())
                                .collect();
                            for k in invalid {
                                table.remove(&k);
                            }
                        } else {
                            root.remove("hotkeys");
                        }
                    }
                    table(root, "hotkeys")?
                }
                "updates" => {
                    if broken(&current, page).is_some() {
                        root.remove(page);
                    }
                    table(root, page)?
                }
                _ => {
                    let plugins = table(root, "plugins")?;
                    // Preserve broken tables unless the switch is the only setting.
                    // Non-tables must be replaced.
                    if broken(&current, page).is_some()
                        && (key != "enabled"
                            || SWITCH_ONLY.contains(&page)
                            || page == "calendar"
                            || !plugins.get(page).is_some_and(Item::is_table_like))
                    {
                        plugins.remove(page);
                        if !current.enabled(page) {
                            set_value(table(plugins, page)?, "enabled", &V::Bool(false));
                        }
                    }
                    table(plugins, page)?
                }
            };
            // Quicklinks also rereads its table directly on start. Omit the default.
            if unset
                || ((key == "enabled" || (page == "calendar" && key == "reminder_seconds"))
                    && value == &field.default)
            {
                section.remove(key);
            } else if rollback.is_none() {
                set_value(section, key, value);
            }
            let text = doc.to_string();
            let mut config = Config::parse(&text);
            let toggling = key == "enabled";
            if let Some(error) = broken(&config, page) {
                if !toggling || current.section_errors.get(page) != Some(&error) {
                    return Err(error);
                }
            } else if toggling && current.section_errors.contains_key(page) {
                repaired = Some(toml::from_str(&text).map_err(|_| "Invalid TOML in config.toml")?);
            }
            config.path = Some(path.clone());
            staged = Some(config);
            Ok(())
        })
        .map_err(|e| {
            if let Some((account, old)) = rollback
                && self
                    .vault
                    .put(account, old.as_ref().map(|v| v.as_str()))
                    .is_err()
            {
                return SaveError::Edit(if is_ssh_account(account) {
                    "Save failed and Keychain could not be restored. Check the stored passphrase."
                        .into()
                } else {
                    "Save failed and Keychain could not be restored. Check the stored key.".into()
                });
            }
            e
        })?;
        let mut config = staged.expect("successful edit staged the configuration");
        // A successful write is authoritative, even if the vault becomes unavailable
        // immediately afterwards. Other field edits need a fresh lookup.
        let enabling =
            page == "calendar" && key == "enabled" && value == &V::Bool(true) && !was_enabled;
        let (key, lookup_error) = match change {
            Change::Set(_) if ssh_secret => (None, None),
            Change::Set(raw) => (Some(Secret::new(raw.trim().to_owned())), None),
            Change::Field(_) if plugin_page && config.enabled(page) => {
                match secret(self.vault.as_ref(), page) {
                    Ok(key) => (key, None),
                    Err(e) => (None, Some(e)),
                }
            }
            _ => (None, None),
        };
        let replacement = plugin_page.then(|| {
            plugin_with_keys(
                &mut config,
                page,
                key.as_ref().map(|k| k.as_str()),
                Some(Arc::new(self.clone())),
            )
        });
        let calendar_prompt = enabling && config.enabled("calendar") && config.calendar.is_some();
        Ok(Saved {
            calendar_changed: page == "calendar",
            calendar_prompt,
            repaired,
            config,
            replacement,
            lookup_error,
        })
    }

    /// Edit only the requested appearance key in the latest document. Reset
    /// removes both keys in this one edit. A table section keeps its other
    /// keys (valid, invalid or unknown) and comments; a non-table section
    /// has no sibling to keep, so an explicit edit replaces it. The staged
    /// parse is returned only after the write succeeds, so a remaining
    /// invalid sibling still yields its warning instead of failing the save.
    pub(super) fn save_appearance(&self, edit: AppearanceEdit) -> Result<Config, SaveError> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| SaveError::Edit("Configuration folder unavailable".into()))?;
        let mut staged = None;
        config_file::edit(path, |doc| {
            let root = doc.as_table_mut();
            // Normalize a non-table section once; every edit then sees a
            // table (or nothing) and needs no scalar re-checks.
            if root
                .get("appearance")
                .is_some_and(|item| !item.is_table_like())
            {
                root.remove("appearance");
            }
            let set = match edit {
                AppearanceEdit::Theme(id) => Some(("theme", id)),
                AppearanceEdit::Icons(Some(id)) => Some(("icon_set", id)),
                _ => None,
            };
            let remove: &[&str] = match edit {
                AppearanceEdit::Reset => &["theme", "icon_set"],
                AppearanceEdit::Icons(None) => &["icon_set"],
                _ => &[],
            };
            if let Some((key, id)) = set {
                let section = table(root, "appearance")?;
                set_value(section, key, &V::String(id.slug().into()));
            } else if let Some(section) =
                root.get_mut("appearance").and_then(Item::as_table_like_mut)
            {
                for key in remove {
                    section.remove(key);
                }
            }
            let text = doc.to_string();
            let mut config = Config::parse(&text);
            config.path = Some(path.clone());
            staged = Some(config);
            Ok(())
        })?;
        Ok(staged.expect("successful edit staged the configuration"))
    }
}

pub(super) fn bindings(config: &Config, manifests: &[Manifest]) -> Vec<(String, String, String)> {
    let mut rows = vec![("hotkey".into(), "Show Sigil".into(), config.hotkey.clone())];
    rows.extend(
        config
            .effective(manifests)
            .map(|(_, key, title, value)| (key, title.into(), value.into())),
    );
    rows
}

// Only conflict checks see these commands. Constructors are inert until start;
// each fallback manifest is constructed at most once.
fn conflict_manifest(m: &Manifest) -> &Manifest {
    use std::sync::OnceLock;
    static FALLBACKS: [OnceLock<Manifest>; PLUGINS.len()] =
        [const { OnceLock::new() }; PLUGINS.len()];
    if (m.commands.is_empty() || m.id.0 == "devtools")
        && let Some(i) = PLUGINS.iter().position(|&(id, _, _)| id == m.id.0)
    {
        return FALLBACKS[i]
            .get_or_init(|| plugin(&mut Config::default(), m.id.0, None).manifest());
    }
    m
}

pub(super) fn check_shortcut(
    config: &Config,
    manifests: &[Manifest],
    key: &str,
    value: &str,
) -> Result<(), String> {
    if key == "hotkey" && value.is_empty() {
        return Err("The Sigil shortcut is required.".into());
    }
    if value.is_empty() {
        return Ok(());
    }
    let shortcut = value
        .parse::<rune::Shortcut>()
        .map_err(|_| "Invalid shortcut")?;
    shortcut
        .require_modifier()
        .map_err(|_| "Include a modifier key or choose a function key")?;
    let all = manifests
        .iter()
        .map(conflict_manifest)
        .cloned()
        .collect::<Vec<_>>();
    for (other, title, spec) in bindings(config, &all) {
        if other != key && spec.parse::<rune::Shortcut>().ok().as_ref() == Some(&shortcut) {
            return Err(format!("Already used by {title}. Choose another shortcut."));
        }
    }
    Ok(())
}
