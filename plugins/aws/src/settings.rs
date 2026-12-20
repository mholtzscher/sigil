use serde::{Deserialize, Deserializer, de::Error as _};
use sigil_core::settings::{FieldKind, SettingField, SettingValue, SettingsSchema};

/// Configuration decoded from `[plugins.aws]`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// AWS access portal URL, normalized with no trailing slash.
    /// Empty string decodes as `None`.
    #[serde(deserialize_with = "deserialize_start_url")]
    pub start_url: Option<String>,
    /// AWS Region hosting IAM Identity Center (e.g. `us-east-1`).
    /// Empty string decodes as `None`.
    #[serde(deserialize_with = "deserialize_region")]
    pub region: Option<String>,
    /// Optional AWS Region for the console landing page `&destination=...`.
    /// Empty string decodes as `None` (omits `destination`).
    #[serde(deserialize_with = "deserialize_region")]
    pub default_console_region: Option<String>,
}

/// Validated pair required to run sync and build console links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalConfig {
    pub start_url: String,
    pub region: String,
    pub default_console_region: Option<String>,
}

impl Settings {
    pub fn portal(&self) -> Option<PortalConfig> {
        Some(PortalConfig {
            start_url: validate_start_url(self.start_url.as_deref()?).ok()??,
            region: validate_region(self.region.as_deref()?).ok()??,
            default_console_region: validate_region(
                self.default_console_region.as_deref().unwrap_or_default(),
            )
            .ok()?,
        })
    }
}

pub fn validate_start_url(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let invalid = "Enter an HTTPS portal URL without credentials, query or fragment.";
    let url = url::Url::parse(raw).map_err(|_| invalid)?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid.into());
    }
    Ok(Some(url.as_str().trim_end_matches('/').into()))
}

pub fn validate_region(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let mut parts = raw.split('-');
    let prefix = parts.next().unwrap();
    let number = parts.next_back().unwrap_or_default();
    let letters = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase());
    if raw.len() > 32
        || prefix.len() != 2
        || !letters(prefix)
        || number.is_empty()
        || !number.bytes().all(|b| b.is_ascii_digit())
        || !parts.next().is_some_and(letters)
        || !parts.all(letters)
    {
        return Err("Enter an AWS region such as us-east-1.".into());
    }
    Ok(Some(raw.into()))
}

fn deserialize_start_url<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    validate_start_url(&String::deserialize(d)?).map_err(D::Error::custom)
}
fn deserialize_region<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    validate_region(&String::deserialize(d)?).map_err(D::Error::custom)
}
pub fn settings_schema() -> SettingsSchema {
    let field =
        |key: &str, label: &str, help: &str, check: fn(&str) -> Result<(), String>| SettingField {
            key: key.into(),
            label: label.into(),
            help: help.into(),
            kind: FieldKind::Validated { check },
            default: SettingValue::String(String::new()),
        };
    let region = |s: &str| validate_region(s).map(drop);
    SettingsSchema {
        fields: vec![
            field(
                "start_url",
                "Start URL",
                "AWS access portal URL, such as https://example.awsapps.com/start.",
                |s| validate_start_url(s).map(drop),
            ),
            field(
                "region",
                "Region",
                "Region hosting IAM Identity Center, such as us-east-1.",
                region,
            ),
            field(
                "default_console_region",
                "Default console region",
                "Leave blank to use the AWS console default.",
                region,
            ),
        ],
    }
}
