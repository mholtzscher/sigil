//! Search GitHub repositories and browse open pull requests in Sigil.
mod model;
mod provider;
#[cfg(test)]
mod schema_props;
mod sync;
#[cfg(test)]
mod sync_props;
#[cfg(test)]
mod tests;
mod view;

pub use model::*;
pub use provider::{GraphQl, Provider, RepoPage};
use serde::{Deserialize, Deserializer, de::Error as _};
use sigil_core::{
    Action, Command, CommandId, Host, Icon, Item, Manifest, Outcome, Payload, Plugin, Query, View,
    settings::{FieldKind, SettingField, SettingValue, SettingsSchema},
};
use std::{collections::HashSet, sync::Arc};

/// Configuration for `[plugins.github]`.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Personal access token. The shell injects the keychain value; this config value is the fallback.
    #[serde(deserialize_with = "optional_text")]
    pub token: Option<String>,
    /// Organization logins whose repositories are listed. Case-insensitive, deduplicated.
    #[serde(deserialize_with = "orgs")]
    pub orgs: Vec<String>,
    /// Minutes between background refreshes. 5..=1440, default 15.
    #[serde(deserialize_with = "refresh_minutes")]
    pub refresh_minutes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            token: None,
            orgs: vec![],
            refresh_minutes: 15,
        }
    }
}

fn optional_text<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.filter(|s| !s.is_empty()))
}

fn orgs<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut names = Vec::<String>::deserialize(d)?;
    let mut seen = HashSet::new();
    for name in &names {
        if !(1..=39).contains(&name.len())
            || !name.as_bytes()[0].is_ascii_alphanumeric()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(D::Error::custom("Invalid GitHub organization login"));
        }
    }
    names.retain(|name| seen.insert(name.to_ascii_lowercase()));
    Ok(names)
}

fn refresh_minutes<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let minutes = u64::deserialize(d)?;
    if !(5..=1440).contains(&minutes) {
        return Err(D::Error::custom(
            "refresh_minutes must be between 5 and 1440",
        ));
    }
    Ok(minutes)
}

pub fn settings_schema() -> SettingsSchema {
    let fields = vec![
        SettingField {
            key: "token".into(),
            label: "Personal access token".into(),
            help: "Classic token with the repo and read:org scopes. Fine-grained tokens see one owner only.".into(),
            kind: FieldKind::Secret { account: "github.token".into() },
            default: SettingValue::String(String::new()),
        },
        SettingField {
            key: "orgs".into(),
            label: "Organizations".into(),
            help: "List GitHub organization logins to include their repositories.".into(),
            kind: FieldKind::List,
            default: SettingValue::List(vec![]),
        },
        SettingField {
            key: "refresh_minutes".into(),
            label: "Refresh interval (minutes)".into(),
            help: "Refresh repositories and pull requests every 5 to 1440 minutes.".into(),
            kind: FieldKind::Number { min: 5., max: 1440., integer: true },
            default: SettingValue::Integer(Settings::default().refresh_minutes as i64),
        },
    ];
    SettingsSchema { fields }
}

pub struct GitHub(Arc<sync::Sync>);

impl Settings {
    fn token(&self) -> Option<&str> {
        self.token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

impl GitHub {
    pub fn new(settings: Settings) -> Self {
        let token = settings.token();
        let provider = Arc::new(GraphQl::new(token.unwrap_or_default().to_owned()));
        Self(Arc::new(sync::Sync::new(
            &settings,
            provider,
            token.is_some(),
        )))
    }
    pub fn with_provider(settings: Settings, provider: Arc<dyn Provider>) -> Self {
        Self(Arc::new(sync::Sync::new(
            &settings,
            provider,
            settings.token().is_some(),
        )))
    }
}

impl Plugin for GitHub {
    fn manifest(&self) -> Manifest {
        Manifest::new("github", "GitHub")
            .command(Command::view("repos", "Search Repositories").icon(Icon::Symbol("repo")))
            .command(Command::view("prs", "Pull Requests").icon(Icon::Symbol("pull-request")))
    }

    fn start(&self, host: Host) {
        self.0.start(&host)
    }
    fn stop(&self) {
        self.0.stop()
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        match cmd.0 {
            "repos" => Some(view::repos(self.0.clone(), host, "")),
            "prs" => Some(view::prs(self.0.clone(), host, "")),
            _ => None,
        }
    }
    fn suggest(&self, q: &Query) -> Vec<Item> {
        let Some((prefix, terms)) = q.as_str().split_once(char::is_whitespace) else {
            return vec![];
        };
        let terms = terms.trim();
        if !prefix.eq_ignore_ascii_case("gh")
            || terms.is_empty()
            || terms.eq_ignore_ascii_case("pr")
        {
            return vec![];
        }
        let (cmd, label, icon, terms) = match terms.split_once(char::is_whitespace) {
            Some((prefix, rest)) if prefix.eq_ignore_ascii_case("pr") => {
                ("prs", "pull requests", "pull-request", rest.trim())
            }
            _ => ("repos", "GitHub repositories", "repo", terms),
        };
        vec![
            Item::new(
                "suggest",
                format!("Search {label} for “{terms}”"),
                Action::new(
                    format!("Search {label}"),
                    Payload(format!("{cmd}:{terms}").into()),
                ),
            )
            .icon(Icon::Symbol(icon)),
        ]
    }
    fn perform(&self, p: Payload, host: &Host) -> Outcome {
        match p.0.split_once(':') {
            Some(("repos", terms)) => {
                Outcome::Push(view::repos(self.0.clone(), host.clone(), terms))
            }
            Some(("prs", terms)) => Outcome::Push(view::prs(self.0.clone(), host.clone(), terms)),
            _ => Outcome::Done(vec![]),
        }
    }
}
