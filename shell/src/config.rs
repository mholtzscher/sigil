use sigil_core::{CommandRef, Manifest};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
};

/// Settings are decoded independently so unrelated errors cannot erase privacy preferences.
pub(crate) struct Config {
    /// Exact source used at startup, also used for conflict-checked quicklink edits.
    pub path: Option<PathBuf>,
    pub updates: UpdateSettings,
    pub hotkey: String,
    pub hotkeys: HashMap<String, String>,
    /// The active instance built alongside the registry's plugin list.
    pub calendar: Option<std::sync::Arc<crate::calendar::Calendar>>,
    /// Meeting reminder lead in seconds; `None` means reminders are off.
    pub calendar_reminder_seconds: Option<u64>,
    pub clipboard: sigil_clipboard::Settings,
    pub aws: Option<sigil_aws::Settings>,
    pub devtools: Option<sigil_devtools::Config>,
    pub gif: Option<sigil_gif::Settings>,
    pub github: Option<sigil_github::Settings>,
    pub emoji: Option<sigil_emoji::Settings>,
    pub quicklinks: Option<sigil_quicklinks::Settings>,
    pub scripts: Option<sigil_scripts::Settings>,
    capture_off: bool,
    disabled: HashSet<String>,
    plugin_ids: Vec<String>,
    pub section_errors: HashMap<String, String>,
    pub errors: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateSettings {
    pub channel: crate::update::feed::Channel,
    pub check: bool,
}
impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            channel: Default::default(),
            check: true,
        }
    }
}
impl Default for Config {
    fn default() -> Self {
        Self {
            updates: Default::default(),
            path: None,
            hotkey: "alt+space".into(),
            hotkeys: HashMap::new(),
            calendar: None,
            calendar_reminder_seconds: Some(60),
            clipboard: Default::default(),
            aws: Some(Default::default()),
            devtools: Some(Default::default()),
            gif: Some(Default::default()),
            github: Some(Default::default()),
            emoji: Some(Default::default()),
            quicklinks: Some(Default::default()),
            scripts: Some(Default::default()),
            capture_off: false,
            disabled: HashSet::from(["calendar".into()]),
            plugin_ids: vec![],
            section_errors: HashMap::new(),
            errors: vec![],
        }
    }
}
impl Config {
    /// Missing files use defaults; unreadable settings cannot safely enable capture.
    pub fn load() -> Self {
        let root = if cfg!(target_os = "macos") {
            dirs::home_dir().map(|p| p.join(".config"))
        } else {
            dirs::config_dir()
        };
        let Some(root) = root else {
            return Self::unreadable("No configuration directory");
        };
        Self::load_from(root.join("sigil/config.toml"))
    }
    fn load_from(path: PathBuf) -> Self {
        let mut config = match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => Self::unreadable(&e.to_string()),
        };
        config.path = Some(path);
        config
    }
    fn unreadable(reason: &str) -> Self {
        let mut config = Self::default();
        config.disable_capture(reason);
        config
    }
    fn section_error(&mut self, id: &str, message: String) {
        self.section_errors.insert(id.into(), message.clone());
        self.errors.push(message);
    }
    fn disable_capture(&mut self, reason: &str) {
        self.capture_off = true;
        self.section_error("clipboard", format!("Clipboard capture is off: {reason}"));
    }
    pub(crate) fn parse(text: &str) -> Self {
        let mut table = match toml::from_str::<toml::Table>(text) {
            Ok(t) => t,
            Err(_) => return Self::unreadable("Invalid TOML in config.toml"),
        };
        let mut config = Self::default();
        if let Some(value) = table.remove("hotkey") {
            match value.as_str() {
                Some(s) if valid_shortcut(s) => config.hotkey = s.into(),
                _ => config.section_error("general", "Invalid main hotkey".into()),
            }
        }
        if let Some(value) = table.remove("hotkeys") {
            if let toml::Value::Table(bindings) = value {
                for (key, value) in bindings {
                    match value.as_str() {
                        Some(s) if s.is_empty() || valid_shortcut(s) => {
                            config.hotkeys.insert(key, s.into());
                        }
                        _ => config.section_error("hotkeys", format!("Invalid hotkey for {key}")),
                    }
                }
            } else {
                config.section_error("hotkeys", "Expected a [hotkeys] table".into());
            }
        }
        if let Some(value) = table.remove("plugins") {
            if let toml::Value::Table(plugins) = value {
                for (id, mut settings) in plugins {
                    if crate::settings::PLUGINS
                        .iter()
                        .any(|&(name, _, _)| name == id)
                        && let Some(value) =
                            settings.as_table_mut().and_then(|t| t.remove("enabled"))
                    {
                        match value.as_bool() {
                            Some(true) => {
                                config.disabled.remove(&id);
                            }
                            Some(false) => {
                                config.disabled.insert(id.clone());
                            }
                            None => {
                                config.section_error(
                                    &id,
                                    format!("[plugins.{id}] enabled must be a boolean"),
                                );
                                config.disabled.insert(id);
                                continue;
                            }
                        }
                    }
                    match id.as_str() {
                        "calendar" => {
                            #[derive(Default, serde::Deserialize)]
                            #[serde(default, deny_unknown_fields)]
                            struct ReminderSettings {
                                reminder_seconds: Option<String>,
                            }
                            match decode::<ReminderSettings>("calendar", settings, &mut config) {
                                Some(settings) => {
                                    if let Some(value) = &settings.reminder_seconds {
                                        match calendar_reminder_seconds(value) {
                                            Some(seconds) => {
                                                config.calendar_reminder_seconds = seconds;
                                            }
                                            None => {
                                                config.section_error(
                                                    "calendar",
                                                    format!(
                                                        "[plugins.calendar] reminder_seconds must be one of {}",
                                                        CALENDAR_REMINDER_OPTIONS
                                                            .iter()
                                                            .map(|(value, _, _)| *value)
                                                            .collect::<Vec<_>>()
                                                            .join(", ")
                                                    ),
                                                );
                                                config.disabled.insert("calendar".into());
                                            }
                                        }
                                    }
                                }
                                None => {
                                    config.disabled.insert("calendar".into());
                                }
                            }
                        }
                        id if crate::settings::SWITCH_ONLY.contains(&id) => {
                            if !settings.as_table().is_some_and(|t| t.is_empty()) {
                                config.section_error(
                                    id,
                                    format!("Only `enabled` is supported in [plugins.{id}]"),
                                );
                                config.disabled.insert(id.into());
                            }
                        }
                        "devtools" => config.devtools = decode(&id, settings, &mut config),
                        "aws" => config.aws = decode(&id, settings, &mut config),
                        "gif" => config.gif = decode(&id, settings, &mut config),
                        "github" => config.github = decode(&id, settings, &mut config),
                        "emoji" => config.emoji = decode(&id, settings, &mut config),
                        "quicklinks" => config.quicklinks = decode(&id, settings, &mut config),
                        "scripts" => config.scripts = decode(&id, settings, &mut config),
                        "clipboard" if !settings.is_table() => {
                            config.disable_capture("Expected a [plugins.clipboard] table");
                        }
                        "clipboard" => match settings.try_into() {
                            Ok(settings) => config.clipboard = settings,
                            Err(e) => config
                                .disable_capture(&format!("[plugins.clipboard] {}", e.message())),
                        },
                        _ if settings.is_table() => {
                            config.plugin_ids.push(id);
                        }
                        _ => {
                            config
                                .errors
                                .push(format!("Expected a [plugins.{id}] table"));
                        }
                    }
                }
            } else {
                config.disable_capture("Expected a [plugins] table");
            }
        }
        if let Some(value) = table.remove("updates") {
            if !value.is_table() {
                config.section_error("updates", "Expected an [updates] table".into());
            } else if value.get("channel").is_some_and(|v| !v.is_str()) {
                config.section_error("updates", "[updates] channel must be a string".into());
            } else {
                match value.try_into() {
                    Ok(settings) => config.updates = settings,
                    Err(e) => config.section_error("updates", format!("[updates] {}", e.message())),
                }
            }
        }
        for key in table.keys() {
            config.errors.push(format!("Unknown setting: {key}"));
        }
        config
    }
    pub fn enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }
    /// Validate plugin names against the actual desktop registry.
    pub fn validate_plugins(&mut self, manifests: &[Manifest]) {
        for id in self.plugin_ids.drain(..) {
            if id == "sigil" || !manifests.iter().any(|m| m.id.0 == id) {
                self.errors.push(format!("Unknown plugin: [plugins.{id}]"));
            }
        }
    }
    /// Invalid clipboard settings veto the native watcher even if a plugin subscribes.
    pub fn capture_enabled(&self, manifests: &[Manifest]) -> bool {
        !self.capture_off
            && self.enabled("clipboard")
            && manifests
                .iter()
                .any(|m| m.subscriptions.contains(&sigil_core::Topic::Clipboard))
    }
    /// Includes disabled commands so display and conflict checks use the same overrides as startup.
    pub fn effective<'a>(
        &'a self,
        manifests: &'a [Manifest],
    ) -> impl Iterator<Item = (CommandRef, String, &'static str, &'a str)> + 'a {
        manifests.iter().flat_map(move |m| {
            m.commands.iter().map(move |c| {
                let key = format!("{}.{}", m.id, c.id.0);
                let spec = self
                    .hotkeys
                    .get(&key)
                    .map(String::as_str)
                    .or(c.default_hotkey)
                    .unwrap_or("");
                (
                    CommandRef {
                        plugin: m.id,
                        command: c.id,
                    },
                    key,
                    c.title,
                    spec,
                )
            })
        })
    }
    pub fn bindings(&self, manifests: &[Manifest]) -> Vec<(CommandRef, rune::Shortcut)> {
        self.effective(manifests)
            .filter_map(|(cmd, _, _, spec)| Some((cmd, spec.parse().ok()?)))
            .collect()
    }
}
/// Stored strings, labels and leads for the Calendar meeting reminder.
pub(crate) const CALENDAR_REMINDER_OPTIONS: [(&str, &str, Option<u64>); 7] = [
    ("off", "Off", None),
    ("0", "At start", Some(0)),
    ("30", "30 sec", Some(30)),
    ("60", "1 min", Some(60)),
    ("120", "2 min", Some(120)),
    ("300", "5 min", Some(300)),
    ("600", "10 min", Some(600)),
];

/// Parse a stored reminder lead: Some(None) is off, outer None is invalid.
pub(crate) fn calendar_reminder_seconds(value: &str) -> Option<Option<u64>> {
    CALENDAR_REMINDER_OPTIONS
        .iter()
        .find(|(stored, _, _)| *stored == value)
        .map(|(_, _, seconds)| *seconds)
}

fn valid_shortcut(spec: &str) -> bool {
    spec.parse::<rune::Shortcut>()
        .is_ok_and(|key| key.require_modifier().is_ok())
}
fn decode<T: serde::de::DeserializeOwned>(
    id: &str,
    value: toml::Value,
    config: &mut Config,
) -> Option<T> {
    if !value.is_table() {
        config.section_error(id, format!("[plugins.{id}] disabled: expected a table"));
        return None;
    }
    value
        .try_into()
        .map_err(|e| {
            let message = if id == "github" {
                "Invalid GitHub settings. Check the token, organizations and refresh interval."
            } else if id == "aws" {
                "Invalid AWS settings. Check the start URL and region."
            } else if id == "gif"
                && e.message() != "expected an ISO alpha-2 locale (two ASCII letters)"
            {
                "Invalid GIF settings. Check the key, content filter and cache size."
            } else {
                e.message()
            };
            config.section_error(id, format!("[plugins.{id}] disabled: {message}"))
        })
        .ok()
}
#[cfg(test)]
mod tests {
    #[test]
    fn shell_owns_plugin_switches() {
        for (id, _, _) in crate::settings::PLUGINS {
            assert_eq!(Config::default().enabled(id), id != "calendar");
            for on in [false, true] {
                let c = Config::parse(&format!("[plugins.{id}]\nenabled={on}"));
                assert!(c.errors.is_empty());
                assert_eq!(c.enabled(id), on);
            }
            let c = Config::parse(&format!("[plugins.{id}]\nenabled=1"));
            assert!(c.section_errors.contains_key(id));
            assert!(!c.enabled(id));
        }
        let c = Config::parse("[plugins.clipboard]\nenabled=false\nmax_age_days=5");
        assert!(!c.enabled("clipboard"));
        assert_eq!(c.clipboard.max_age_days, 5);
        for id in crate::settings::SWITCH_ONLY {
            let c = Config::parse(&format!("[plugins.{id}]\nother=true"));
            assert!(c.section_errors.contains_key(id));
        }
        let mut c = Config::parse("[plugins.sigil]\nenabled=false");
        c.validate_plugins(&[Manifest::new("sigil", "Sigil")]);
        assert!(c.enabled("sigil"));
        assert_eq!(c.errors, ["Unknown plugin: [plugins.sigil]"]);
    }

    #[tear_pbt::test]
    fn calendar_config_requires_explicit_opt_in() {
        use tear_pbt::prelude::*;

        let calendar = gens::constant_from([
            ("", false, false),
            ("[plugins.calendar]", false, false),
            ("[plugins.calendar]\nenabled=false", false, false),
            ("[plugins.calendar]\nenabled=true", true, false),
            ("[plugins]\ncalendar={enabled=true}", true, false),
            ("[plugins]\ncalendar=true", false, true),
            ("[plugins.calendar]\nenabled='true'", false, true),
            ("[plugins.calendar]\nenabled=1", false, true),
            ("[plugins.calendar]\nunknown=true", false, true),
        ]);
        let report = property(
            (calendar, gens::bool(), gens::constant_from(["\n", "\r\n"])),
            |_, ((section, enabled, broken), apps, newline)| {
                let text =
                    format!("{section}\n[plugins.apps]\nenabled={apps}\n").replace('\n', newline);
                let config = Config::parse(&text);
                assert_eq!(config.enabled("calendar"), enabled);
                assert_eq!(config.section_errors.contains_key("calendar"), broken);
                assert_eq!(config.errors.len(), usize::from(broken));
                assert_eq!(config.enabled("apps"), apps);
                assert!(config.enabled("processes"));
                assert!(config.calendar.is_none());
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
        eprintln!("{} runs", report.runs);
    }

    #[tear_pbt::test]
    fn calendar_reminder_seconds_parses_validated_strings() {
        use tear_pbt::prelude::*;

        // (TOML fragment, expected lead); outer None = invalid, inner None = off.
        let value = gens::constant_from([
            (None, Some(Some(60))),
            (Some("'off'"), Some(None)),
            (Some("'0'"), Some(Some(0))),
            (Some("'30'"), Some(Some(30))),
            (Some("'60'"), Some(Some(60))),
            (Some("'120'"), Some(Some(120))),
            (Some("'300'"), Some(Some(300))),
            (Some("'600'"), Some(Some(600))),
            (Some("'45'"), None),
            (Some("60"), None),
            (Some("true"), None),
        ]);
        let enabled = gens::constant_from([None, Some(true), Some(false)]);
        let report = property(
            (
                value,
                enabled,
                gens::bool(),
                gens::constant_from(["\n", "\r\n"]),
            ),
            |_, ((fragment, expected), enabled, unknown, newline)| {
                let mut section = "[plugins.calendar]\n".to_string();
                if let Some(enabled) = enabled {
                    section += &format!("enabled={enabled}\n");
                }
                if let Some(fragment) = fragment {
                    section += &format!("reminder_seconds={fragment}\n");
                }
                if unknown {
                    section += "unknown=true\n";
                }
                let config = Config::parse(&section.replace('\n', newline));
                let broken = expected.is_none() || unknown;
                assert_eq!(config.enabled("calendar"), enabled == Some(true) && !broken);
                assert_eq!(config.section_errors.contains_key("calendar"), broken);
                assert_eq!(config.errors.len(), usize::from(broken));
                assert_eq!(
                    config.calendar_reminder_seconds,
                    if broken { Some(60) } else { expected.unwrap() }
                );
                assert!(config.calendar.is_none());
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
        eprintln!("{} runs", report.runs);
    }

    #[test]
    fn updates_settings() {
        use crate::update::feed::Channel;
        let c = Config::parse("[updates]\nchannel='dev'\ncheck=false");
        assert!(c.errors.is_empty());
        assert_eq!(c.updates.channel, Channel::Dev);
        assert!(!c.updates.check);
        for value in ["channel='beta'", "check=1", "unknown=false"] {
            let c = Config::parse(&format!("[updates]\n{value}"));
            assert!(c.errors[0].contains("[updates]"));
            assert_eq!(c.updates.channel, Channel::Stable);
            assert!(c.updates.check);
        }
    }
    use super::*;
    #[test]
    fn config_path_matches_loaded_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "hotkey='ctrl+space'\n[plugins.quicklinks]\nlinks=[]").unwrap();
        let config = Config::load_from(path.clone());
        assert!(config.errors.is_empty());
        assert_eq!(config.hotkey, "ctrl+space");
        assert_eq!(config.path, Some(path));
        assert!(Config::default().path.is_none());
    }
    #[test]
    fn plugin_configuration_and_command_bindings() {
        use sigil_core::Command;
        let manifests = [Manifest::new("clipboard", "Clipboard")
            .command(Command::view("history", "History").hotkey("cmd+alt+v"))
            .command(Command::view("other", "Other").hotkey("cmd+o"))
            .command(Command::view("extra", "Extra"))];
        let defaults = Config::default().bindings(&manifests);
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[0].1, "cmd+alt+v".parse().unwrap());
        let mut config = Config::parse(
            r#"
            [hotkeys]
            "clipboard.history"="ctrl+shift+v"
            "clipboard.other"=""
            "clipboard.extra"="alt+o"
            [plugins.clipboard]
            max_age_days=5
            max_entries=25
            ignore_apps=["com.example.private"]
            [plugins.future]
            foo=true
        "#,
        );
        let bound = config.bindings(&manifests);
        assert_eq!(bound.len(), 2);
        assert_eq!(bound[0].1, "ctrl+shift+v".parse().unwrap());
        assert_eq!(bound[1].0.command.0, "extra");
        assert_eq!(config.clipboard.max_age_days, 5);
        assert_eq!(config.clipboard.max_entries, Some(25));
        assert_eq!(config.clipboard.ignore_apps, ["com.example.private"]);

        config.validate_plugins(&manifests);
        assert_eq!(config.errors, ["Unknown plugin: [plugins.future]"]);
    }
    #[test]
    fn independent_settings_and_capture_veto() {
        use sigil_core::Plugin;
        let manifests = [sigil_clipboard::Clipboard::new(Default::default()).manifest()];
        let config = Config::parse(
            "hotkey=123\n[hotkeys]\n'clipboard.history'='broken-key'\n[plugins.clipboard]\nignore_apps=['private']",
        );
        assert_eq!(config.hotkey, "alt+space");
        assert_eq!(config.errors.len(), 2);
        assert_eq!(config.clipboard.ignore_apps, ["private"]);
        assert!(config.capture_enabled(&manifests));
        assert!(!config.capture_enabled(&[]));
        let config = Config::parse(
            "hotkey='ctrl+space'\n[hotkeys]\n'clipboard.history'=''\n[plugins.clipboard]\nunknown=1",
        );
        assert_eq!(config.hotkey, "ctrl+space");
        assert!(config.bindings(&manifests).is_empty());
        assert!(!config.capture_enabled(&manifests));
        assert!(
            config.errors[0].contains("capture is off") && config.errors[0].contains("unknown")
        );
        assert!(!Config::parse("[plugins.clipboard]\nenabled=1").capture_enabled(&manifests));
        assert!(!Config::parse("[plugins.clipboard").capture_enabled(&manifests));
        assert!(!Config::parse("[plugins]\nclipboard=[]").capture_enabled(&manifests));
    }

    #[test]
    fn github_config_accepts_fallback_and_plugin_switch() {
        let config = Config::parse(
            "[plugins.github]\nenabled=false\ntoken='fallback'\norgs=['example']\nrefresh_minutes=5",
        );
        assert!(!config.enabled("github"));
        let settings = config.github.unwrap();
        assert_eq!(settings.token.as_deref(), Some("fallback"));
        assert_eq!(settings.orgs, ["example"]);
        assert_eq!(settings.refresh_minutes, 5);
    }

    #[test]
    fn gif_section_and_command_override() {
        let config =
            Config::parse("[plugins.gif]\ncontent_filter='high'\n[hotkeys]\n'gif.search'='cmd+g'");
        assert!(config.errors.is_empty());
        assert_eq!(
            config.gif.as_ref().unwrap().content_filter,
            sigil_gif::ContentFilter::High
        );
        let manifest = Manifest::new("gif", "GIFs")
            .command(sigil_core::Command::view("search", "Search GIFs"));
        assert_eq!(config.bindings(&[manifest]).len(), 1);
        let invalid = Config::parse("[plugins.gif]\ncontent_filter='other'");
        assert!(invalid.gif.is_none() && invalid.emoji.is_some() && !invalid.capture_off);
        assert_eq!(invalid.errors.len(), 1);
    }
    #[test]
    fn slice_three_plugin_sections_are_independent() {
        let valid = Config::parse(
            r#"
            [plugins.emoji]
            skin_tone="medium-dark"
            [plugins.quicklinks]
            links=[{name="Search",url="https://example.org/{query}"}]
            [plugins.scripts]
            extra_dirs=["/scripts"]
        "#,
        );
        assert!(valid.errors.is_empty());
        assert!(matches!(
            valid.emoji.unwrap().skin_tone,
            sigil_emoji::SkinTone::MediumDark
        ));
        assert_eq!(valid.quicklinks.unwrap().links.len(), 1);
        assert_eq!(
            valid.scripts.unwrap().extra_dirs,
            [std::path::PathBuf::from("/scripts")]
        );
        for (index, section) in ["emoji", "quicklinks", "scripts"].into_iter().enumerate() {
            let config = Config::parse(&format!("[plugins.{section}]\nunknown=true"));
            assert_eq!(config.errors.len(), 1);
            assert!(config.errors[0].contains(section));
            assert_eq!(
                [
                    config.emoji.is_none(),
                    config.quicklinks.is_none(),
                    config.scripts.is_none()
                ],
                [index == 0, index == 1, index == 2]
            );
        }
    }

    #[test]
    fn aws_config_normalizes_portal_and_respects_switch() {
        let config = Config::parse(
            "[plugins.aws]\nenabled=false\nstart_url='https://acme.awsapps.com/start/'\nregion='us-east-1'\ndefault_console_region='eu-west-1'",
        );
        assert!(config.errors.is_empty());
        assert!(!config.enabled("aws"));
        let aws = config.aws.unwrap();
        assert_eq!(
            aws.start_url.as_deref(),
            Some("https://acme.awsapps.com/start")
        );
        assert_eq!(aws.region.as_deref(), Some("us-east-1"));
        assert_eq!(aws.default_console_region.as_deref(), Some("eu-west-1"));
    }

    #[tear_pbt::test]
    fn malformed_aws_section_isolated() {
        use sigil_core::Plugin;
        use tear_pbt::prelude::*;

        let manifests = [sigil_clipboard::Clipboard::new(Default::default()).manifest()];
        let invalid =
            "[plugins.aws] disabled: Invalid AWS settings. Check the start URL and region.";
        let bad_switch = "[plugins.aws] enabled must be a boolean";
        let aws = gens::constant_from([
            (
                "[plugins]\naws='bad'",
                "[plugins.aws] disabled: expected a table",
            ),
            (
                "[plugins.aws]\nstart_url='http://acme.awsapps.com/start'",
                invalid,
            ),
            (
                "[plugins.aws]\nstart_url='https://acme.awsapps.com/start?q=1'",
                invalid,
            ),
            (
                "[plugins.aws]\nstart_url='https://acme.awsapps.com/start#private'",
                invalid,
            ),
            ("[plugins.aws]\nregion='US-EAST-1'", invalid),
            (
                "[plugins.aws]\ndefault_console_region='bad region'",
                invalid,
            ),
            ("[plugins.aws]\nextra=1", invalid),
            ("[plugins.aws]\nenabled=1", bad_switch),
        ]);
        property(
            (
                aws,
                gens::vec(
                    gens::constant_from(["com.example.private", "org.example.secret"]),
                    1..=3,
                ),
                gens::constant_from([1u32, 50, 100]),
                gens::constant_from(["ctrl+h", "cmd+j"]),
                gens::u64_range(5..=20),
            ),
            |_, ((section, expected), apps, limit, key, minutes)| {
                let config = Config::parse(&format!(
                    "{section}
                [plugins.clipboard]
                ignore_apps={apps:?}
                max_entries={limit}
                [hotkeys]
                'clipboard.history'='{key}'
                [plugins.github]
                refresh_minutes={minutes}"
                ));
                assert_eq!(
                    config.section_errors.get("aws").map(String::as_str),
                    Some(expected)
                );
                assert_eq!(config.errors, [expected]);
                if expected == bad_switch {
                    assert!(!config.enabled("aws"));
                } else {
                    assert!(config.aws.is_none());
                }
                assert_eq!(config.clipboard.ignore_apps, apps);
                assert_eq!(config.clipboard.max_entries, Some(limit));
                assert!(config.capture_enabled(&manifests));
                assert_eq!(config.hotkeys["clipboard.history"], key);
                assert!(config.enabled("github"));
                assert_eq!(config.github.unwrap().refresh_minutes, minutes);
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }
}
