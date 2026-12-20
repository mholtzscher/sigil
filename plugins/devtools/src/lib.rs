//! Local developer tools for Sigil.

mod inspect;
mod json;
#[cfg(test)]
mod props;
mod text;
mod uuid;
mod view;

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
        }
    }
}

#[derive(Default)]
pub struct DevTools {
    config: Config,
}

impl DevTools {
    pub fn new(config: Config) -> Self {
        Self { config }
    }
}

/// Commands with a live input view. UUID actions run directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    InspectJwt,
    ConvertTimestamp,
    InspectUrl,
    FormatJson,
    MinifyJson,
    ValidateJson,
    StringifyJson,
    UnstringifyJson,
    EncodeBase64,
    DecodeBase64,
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
    let fields = [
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
    SettingsSchema { fields }
}

impl Operation {
    fn title(self) -> &'static str {
        use Operation::*;
        match self {
            InspectJwt => "Inspect JWT",
            ConvertTimestamp => "Convert Timestamp",
            InspectUrl => "Inspect URL",
            FormatJson => "Format JSON",
            MinifyJson => "Minify JSON",
            ValidateJson => "Validate JSON",
            StringifyJson => "Stringify JSON",
            UnstringifyJson => "Unstringify JSON",
            EncodeBase64 => "Encode Base64",
            DecodeBase64 => "Decode Base64",
            ConvertCase => "Convert Case",
        }
    }

    fn run(self, input: &str) -> Output {
        use Operation::*;
        match self {
            InspectJwt | ConvertTimestamp | InspectUrl => inspect::run(self, input),
            FormatJson | MinifyJson | ValidateJson | StringifyJson | UnstringifyJson => {
                json::run(self, input)
            }
            EncodeBase64 | DecodeBase64 | ConvertCase => text::run(self, input),
        }
    }

    fn registration(self) -> (&'static str, &'static [&'static str]) {
        use Operation::*;
        match self {
            InspectJwt => ("jwt", &["decode", "token", "claims"]),
            ConvertTimestamp => ("timestamp", &["unix", "epoch", "date", "time"]),
            InspectUrl => ("url", &["parse", "uri", "query", "link"]),
            FormatJson => ("format-json", &["pretty", "beautify", "indent"]),
            MinifyJson => ("minify-json", &["unformat", "compact", "compress"]),
            ValidateJson => ("validate-json", &["check", "lint"]),
            StringifyJson => ("stringify-json", &["escape", "quote"]),
            UnstringifyJson => ("unstringify-json", &["unescape", "unquote"]),
            EncodeBase64 => ("encode-base64", &["b64"]),
            DecodeBase64 => ("decode-base64", &["b64"]),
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
            (FormatJson, c.json),
            (MinifyJson, c.json),
            (ValidateJson, c.json),
            (StringifyJson, c.json),
            (UnstringifyJson, c.json),
            (EncodeBase64, c.base64),
            (DecodeBase64, c.base64),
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
                .icon(Icon::Symbol("terminal"));
            command.keywords.extend_from_slice(aliases);
            manifest.commands.push(command);
        }
        manifest
    }
    fn start(&self, host: Host) {
        if self.config.uuid {
            host.publish(uuid::items());
        }
    }
    fn open(&self, cmd: &CommandId, _host: Host) -> Option<Box<dyn View>> {
        self.operations()
            .find(|op| op.registration().0 == cmd.0)
            .map(view::open)
    }
    fn perform(&self, payload: Payload, _host: &Host) -> Outcome {
        if self.config.uuid {
            uuid::perform(payload)
        } else {
            Outcome::Done(vec![Effect::Hud("UUID generation is disabled".into())])
        }
    }
}
