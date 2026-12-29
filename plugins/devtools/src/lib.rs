//! Local developer tools for Sigil.

mod inspect;
mod json;
#[cfg(test)]
mod props;
mod text;
mod uuid;
mod view;

pub use sigil_message::fixture as message_fixture;

/// Keychain account for the SSH key passphrase. The secret itself is
/// never part of [`Config`].
pub const SSH_ACCOUNT: &str = "devtools.ssh_passphrase";

use serde::{Deserialize, Serialize};
use sigil_core::{
    Command, CommandId, Effect, Host, Icon, Manifest, Outcome, Payload, Plugin, View,
    settings::{FieldKind, SettingField, SettingValue, SettingsSchema},
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub uuid: bool,
    pub jwt: bool,
    pub timestamp: bool,
    pub url: bool,
    pub json: bool,
    pub base64: bool,
    pub case: bool,
    pub message: bool,
    pub ssh_key_path: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            uuid: true,
            jwt: true,
            timestamp: true,
            url: true,
            json: true,
            base64: true,
            case: true,
            message: true,
            ssh_key_path: sigil_message::DEFAULT_KEY_PATH.into(),
        }
    }
}

pub struct DevTools {
    config: Config,
    message_keys: std::sync::Arc<dyn sigil_message::KeySource>,
}

impl Default for DevTools {
    fn default() -> Self {
        Self::new(Config::default())
    }
}

impl DevTools {
    pub fn new(config: Config) -> Self {
        let message_keys: std::sync::Arc<dyn sigil_message::KeySource> =
            std::sync::Arc::new(config.ssh_key_path.clone());
        Self {
            config,
            message_keys,
        }
    }

    /// Inject the live key source (e.g. the shell vault provider),
    /// overriding the configured `ssh_key_path` string source.
    pub fn with_message_keys(mut self, keys: std::sync::Arc<dyn sigil_message::KeySource>) -> Self {
        self.message_keys = keys;
        self
    }
}

/// Commands with a live input view. UUID actions run directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    InspectJwt,
    ConvertTimestamp,
    InspectUrl,
    Json,
    Base64,
    ConvertCase,
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    section: Option<&'static str>,
    /// Safe to display while masked. Input-derived names belong in key.
    label: &'static str,
    key: Option<String>,
    /// Exact text to copy.
    value: String,
    /// Plain text detail when it differs from the copied value.
    preview: Option<String>,
    language: Option<&'static str>,
}

impl Row {
    fn json(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            language: Some("json"),
            ..Self::new(label, value)
        }
    }

    fn new(label: &'static str, value: impl Into<String>) -> Self {
        Self {
            label,
            key: None,
            section: None,
            value: value.into(),
            preview: None,
            language: None,
        }
    }
}

/// Errors explain how to correct the input and never offer a copy action.
type Output = Result<Vec<Row>, String>;

pub fn settings_schema() -> SettingsSchema {
    let mut fields: Vec<SettingField> = [
        ("uuid", "UUID", "Generate random or time-ordered UUIDs."),
        (
            "jwt",
            "JWT",
            "Inspect token contents without verifying signatures.",
        ),
        (
            "timestamp",
            "Timestamp",
            "Convert Unix timestamps and dates.",
        ),
        ("url", "URL", "Inspect URL components."),
        (
            "json",
            "JSON",
            "Format, minify, validate, stringify and unstringify JSON.",
        ),
        ("base64", "Base64", "Encode and decode text."),
        ("case", "Case", "Convert text between naming conventions."),
        (
            "message",
            "Encrypt or Decrypt Text",
            "Show the launcher command. Clipboard History keeps its own action.",
        ),
    ]
    .into_iter()
    .map(|(key, label, help)| SettingField {
        key: key.into(),
        label: label.into(),
        help: help.into(),
        kind: FieldKind::Toggle,
        default: SettingValue::Bool(true),
    })
    .collect();
    fields.push(SettingField {
        key: "ssh_key_path".into(),
        label: "SSH private key".into(),
        help: "Decrypt text in Dev Tools and Clipboard History with this key.".into(),
        kind: FieldKind::File,
        default: SettingValue::String(sigil_message::DEFAULT_KEY_PATH.into()),
    });
    #[cfg(target_os = "macos")]
    fields.push(SettingField {
        key: "ssh_passphrase".into(),
        label: "SSH key passphrase".into(),
        help:
            "Optional. Save one passphrase in macOS Keychain. It works only with the matching key."
                .into(),
        kind: FieldKind::Secret {
            account: SSH_ACCOUNT.into(),
        },
        default: SettingValue::String(String::new()),
    });
    SettingsSchema { fields }
}

impl Operation {
    fn title(self) -> &'static str {
        use Operation::*;
        match self {
            InspectJwt => "Inspect JWT",
            ConvertTimestamp => "Convert Timestamp",
            InspectUrl => "Inspect URL",
            Json => "JSON",
            Base64 => "Base64",
            ConvertCase => "Convert Case",
        }
    }

    fn run(self, input: &str) -> Output {
        use Operation::*;
        match self {
            InspectJwt | ConvertTimestamp | InspectUrl => inspect::run(self, input),
            Json => json::run(input),
            Base64 | ConvertCase => text::run(self, input),
        }
    }

    // Typed input can be more permissive than text we show automatically.
    fn accepts_clipboard(self, input: &str) -> bool {
        use Operation::*;
        let trimmed = input.trim();
        match self {
            InspectJwt => self.run(input).is_ok(),
            ConvertTimestamp => {
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
                ((9..=14).contains(&trimmed.len()) && digits(trimmed)
                    || trimmed.strip_suffix("ms").is_some_and(digits)
                    || chrono::DateTime::parse_from_rfc3339(trimmed).is_ok())
                    && self.run(input).is_ok()
            }
            InspectUrl => url::Url::parse(input).is_ok_and(|url| url.has_host()),
            Json => trimmed.starts_with(['{', '[', '"']) && self.run(input).is_ok(),
            Base64 => trimmed.len() >= 4 && text::decode(trimmed).is_some(),
            ConvertCase => {
                input.len() <= 100
                    && !input.contains(['\r', '\n'])
                    && input.chars().any(char::is_alphabetic)
            }
        }
    }

    fn registration(self) -> (&'static str, &'static [&'static str]) {
        use Operation::*;
        match self {
            InspectJwt => ("jwt", &["decode", "token", "claims"]),
            ConvertTimestamp => ("timestamp", &["unix", "epoch", "date", "time"]),
            InspectUrl => ("url", &["parse", "uri", "query", "link"]),
            Json => (
                "json",
                &[
                    "format",
                    "pretty",
                    "beautify",
                    "indent",
                    "minify",
                    "unformat",
                    "compact",
                    "compress",
                    "validate",
                    "check",
                    "lint",
                    "stringify",
                    "escape",
                    "quote",
                    "unstringify",
                    "unescape",
                    "unquote",
                    "Format JSON",
                    "Minify JSON",
                    "Validate JSON",
                    "Stringify JSON",
                    "Unstringify JSON",
                ],
            ),
            Base64 => (
                "base64",
                &["b64", "encode", "decode", "Encode Base64", "Decode Base64"],
            ),
            ConvertCase => (
                "case",
                &[
                    "camel",
                    "snake",
                    "kebab",
                    "pascal",
                    "uppercase",
                    "lowercase",
                ],
            ),
        }
    }
}

impl DevTools {
    fn operations(&self) -> impl Iterator<Item = Operation> {
        use Operation::*;
        let c = &self.config;
        [
            (InspectJwt, c.jwt),
            (ConvertTimestamp, c.timestamp),
            (InspectUrl, c.url),
            (Json, c.json),
            (Base64, c.base64),
            (ConvertCase, c.case),
        ]
        .into_iter()
        .filter_map(|(op, enabled)| enabled.then_some(op))
    }
}

impl Plugin for DevTools {
    fn manifest(&self) -> Manifest {
        let mut manifest = Manifest::new("devtools", "Dev Tools");
        for op in self.operations() {
            let (id, aliases) = op.registration();
            let mut command = Command::view(id, op.title())
                .keyword("dev")
                .icon(Icon::Symbol("devtools"));
            command.keywords.extend_from_slice(aliases);
            manifest.commands.push(command);
        }
        if self.config.message {
            manifest.commands.push(
                Command::view("message", "Encrypt or Decrypt Text")
                    .keyword("dev")
                    .keyword("encrypt")
                    .keyword("decrypt")
                    .keyword("secret")
                    .keyword("age")
                    .keyword("github")
                    .icon(Icon::Symbol("terminal")),
            );
        }
        manifest
    }
    fn start(&self, host: Host) {
        if self.config.uuid {
            host.publish(uuid::items());
        }
    }
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        self.open_with_query(cmd, host, &sigil_core::Query::new(""))
    }
    fn open_with_query(
        &self,
        cmd: &CommandId,
        host: Host,
        query: &sigil_core::Query,
    ) -> Option<Box<dyn View>> {
        if cmd.0 == "message" {
            return self.config.message.then(|| {
                sigil_message::compose_with_query(host, query.as_str(), self.message_keys.clone())
            });
        }
        self.operations()
            .find(|op| op.registration().0 == cmd.0)
            .map(|op| view::open(op, host))
    }
    fn perform(&self, payload: Payload, _host: &Host) -> Outcome {
        if self.config.uuid {
            uuid::perform(payload)
        } else {
            Outcome::Done(vec![Effect::Hud("UUID generation is disabled".into())])
        }
    }
}
