use launcher_core::{CommandRef, Manifest};
use std::{collections::HashMap, fs, io, path::PathBuf};

/// Settings are decoded independently so unrelated errors cannot erase privacy preferences.
pub(crate) struct Config {
    /// Exact source used at startup, also used for conflict-checked quicklink edits.
    pub path: Option<PathBuf>,
    pub hotkey: String,
    pub hotkeys: HashMap<String, String>,
    pub clipboard: launcher_clipboard::Settings,
    pub gif: Option<launcher_gif::Settings>,
    pub emoji: Option<launcher_emoji::Settings>,
    pub quicklinks: Option<launcher_quicklinks::Settings>,
    pub scripts: Option<launcher_scripts::Settings>,
    capture_off: bool,
    plugin_ids: Vec<String>,
    pub errors: Vec<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            path: None,
            hotkey: "alt+space".into(),
            hotkeys: HashMap::new(),
            clipboard: Default::default(),
            gif: Some(Default::default()),
            emoji: Some(Default::default()),
            quicklinks: Some(Default::default()),
            scripts: Some(Default::default()),
            capture_off: false,
            plugin_ids: vec![],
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
        Self::load_from(root.join("launcher/config.toml"))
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
    fn disable_capture(&mut self, reason: &str) {
        self.capture_off = true;
        self.errors
            .push(format!("Clipboard capture is off: {reason}"));
    }
    fn parse(text: &str) -> Self {
        let mut table = match toml::from_str::<toml::Table>(text) {
            Ok(t) => t,
            Err(e) => return Self::unreadable(e.message()),
        };
        let mut config = Self::default();
        if let Some(value) = table.remove("hotkey") {
            match value.as_str() {
                Some(s) if s.parse::<rune::Shortcut>().is_ok() => config.hotkey = s.into(),
                _ => config.errors.push("Invalid main hotkey".into()),
            }
        }
        if let Some(value) = table.remove("hotkeys") {
            if let toml::Value::Table(bindings) = value {
                for (key, value) in bindings {
                    match value.as_str() {
                        Some(s) if s.is_empty() || s.parse::<rune::Shortcut>().is_ok() => {
                            config.hotkeys.insert(key, s.into());
                        }
                        _ => config.errors.push(format!("Invalid hotkey for {key}")),
                    }
                }
            } else {
                config.errors.push("Expected a [hotkeys] table".into());
            }
        }
        if let Some(value) = table.remove("plugins") {
            if let toml::Value::Table(plugins) = value {
                for (id, settings) in plugins {
                    match id.as_str() {
                        "gif" => config.gif = decode(&id, settings, &mut config.errors),
                        "emoji" => config.emoji = decode(&id, settings, &mut config.errors),
                        "quicklinks" => {
                            config.quicklinks = decode(&id, settings, &mut config.errors)
                        }
                        "scripts" => config.scripts = decode(&id, settings, &mut config.errors),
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
        for key in table.keys() {
            config.errors.push(format!("Unknown setting: {key}"));
        }
        config
    }
    /// Validate plugin names against the actual desktop registry.
    pub fn validate_plugins(&mut self, manifests: &[Manifest]) {
        for id in self.plugin_ids.drain(..) {
            if !manifests.iter().any(|m| m.id.0 == id) {
                self.errors.push(format!("Unknown plugin: [plugins.{id}]"));
            }
        }
    }
    /// Invalid clipboard settings veto the native watcher even if a plugin subscribes.
    pub fn capture_enabled(&self, manifests: &[Manifest]) -> bool {
        !self.capture_off
            && manifests
                .iter()
                .any(|m| m.subscriptions.contains(&launcher_core::Topic::Clipboard))
    }
    /// Explicit empty strings unbind even commands that have a manifest default.
    pub fn bindings(&self, manifests: &[Manifest]) -> Vec<(CommandRef, rune::Shortcut)> {
        let mut bindings = vec![];
        for manifest in manifests {
            for command in &manifest.commands {
                let key = format!("{}.{}", manifest.id, command.id.0);
                let Some(spec) = self
                    .hotkeys
                    .get(&key)
                    .map(String::as_str)
                    .or(command.default_hotkey)
                else {
                    continue;
                };
                if spec.is_empty() {
                    continue;
                }
                match spec.parse() {
                    Ok(shortcut) => bindings.push((
                        CommandRef {
                            plugin: manifest.id,
                            command: command.id,
                        },
                        shortcut,
                    )),
                    Err(e) => eprintln!("Invalid shortcut for {key}: {e}"),
                }
            }
        }
        bindings
    }
}
fn decode<T: serde::de::DeserializeOwned>(
    id: &str,
    value: toml::Value,
    errors: &mut Vec<String>,
) -> Option<T> {
    if !value.is_table() {
        errors.push(format!("[plugins.{id}] disabled: expected a table"));
        return None;
    }
    value
        .try_into()
        .map_err(|e| errors.push(format!("[plugins.{id}] disabled: {}", e.message())))
        .ok()
}
#[cfg(test)]
mod tests {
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
        use launcher_core::Command;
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
        use launcher_core::Plugin;
        let manifests = [launcher_clipboard::Clipboard::new(Default::default()).manifest()];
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
        assert!(!Config::parse("[plugins.clipboard").capture_enabled(&manifests));
        assert!(!Config::parse("[plugins]\nclipboard=[]").capture_enabled(&manifests));
    }

    #[test]
    fn gif_section_and_command_override() {
        let config =
            Config::parse("[plugins.gif]\ncontent_filter='high'\n[hotkeys]\n'gif.search'='cmd+g'");
        assert!(config.errors.is_empty());
        assert_eq!(
            config.gif.as_ref().unwrap().content_filter,
            launcher_gif::ContentFilter::High
        );
        let manifest = Manifest::new("gif", "GIFs")
            .command(launcher_core::Command::view("search", "Search GIFs"));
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
            launcher_emoji::SkinTone::MediumDark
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
}
