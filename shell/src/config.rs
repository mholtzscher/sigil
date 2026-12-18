use serde::Deserialize;
use std::{fs, io};

/// Settings read once before registering desktop shortcuts.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Config {
    pub hotkey: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "alt+space".into(),
        }
    }
}

impl Config {
    /// Keep the launcher reachable even when its settings cannot be parsed.
    pub fn load() -> (Self, Option<String>) {
        let root = if cfg!(target_os = "macos") {
            dirs::home_dir().map(|p| p.join(".config"))
        } else {
            dirs::config_dir()
        };
        let Some(root) = root else {
            return (Self::default(), Some("No configuration directory".into()));
        };
        match fs::read_to_string(root.join("launcher/config.toml")) {
            Ok(text) => match Self::parse(&text) {
                Ok(c) => (c, None),
                Err(e) => (Self::default(), Some(e)),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(e) => (Self::default(), Some(e.to_string())),
        }
    }
    fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        config
            .hotkey
            .parse::<rune::Shortcut>()
            .map_err(|_| format!("Invalid hotkey: {}", config.hotkey))?;
        Ok(config)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings() {
        assert_eq!(Config::parse("").unwrap().hotkey, "alt+space");
        assert_eq!(
            Config::parse("hotkey='ctrl+space'").unwrap().hotkey,
            "ctrl+space"
        );
        assert!(Config::parse("hotkey=123").is_err());
        assert!(Config::parse("hotkey='invalid-key'").is_err());
    }
}
