//! Declarative settings shared by plugins and the shell.
use toml_edit::{Item, TableLike, Value};

/// Settings in display order for one page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsSchema {
    /// Fields with unique keys within this section.
    pub fields: Vec<SettingField>,
}

/// One editable setting.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingField {
    /// TOML key relative to the plugin section.
    pub key: String,
    /// Display name.
    pub label: String,
    /// Inline guidance, empty when unnecessary.
    pub help: String,
    /// Control and validation rules.
    pub kind: FieldKind,
    /// Fallback when the section is missing or invalid. Never include credentials.
    pub default: SettingValue,
}

/// Supported controls and their constraints.
#[derive(Clone, Debug)]
pub enum FieldKind {
    /// Free-form text.
    Text,
    /// Text validated by the plugin before saving.
    /// Equality compares only the variant: code generation may merge different
    /// functions or give the same function multiple addresses.
    Validated {
        /// Check the entered text and return a displayable error without sensitive data.
        check: fn(&str) -> Result<(), String>,
    },
    /// A finite number within inclusive bounds.
    Number {
        /// Lowest permitted value.
        min: f64,
        /// Highest permitted value.
        max: f64,
        /// Require a TOML integer rather than a floating-point value.
        integer: bool,
    },
    /// Boolean switch.
    Toggle,
    /// Pairs of stored value and display label.
    Choice(Vec<(String, String)>),
    /// Credential stored in the OS keychain, never in the settings file.
    Secret {
        /// Keychain account in plugin.field form.
        account: String,
    },
    /// Ordered strings.
    List,
    /// Directory path stored as text.
    Folder,
    /// File path stored as text: empty (reset), absolute, or ~/...
    File,
    /// Keyboard accelerator. Empty disables a command binding.
    Hotkey,
}

impl PartialEq for FieldKind {
    fn eq(&self, other: &Self) -> bool {
        use FieldKind::*;
        match (self, other) {
            (Validated { .. }, Validated { .. }) => true,
            (
                Number { min, max, integer },
                Number {
                    min: lo,
                    max: hi,
                    integer: whole,
                },
            ) => (min, max, integer) == (lo, hi, whole),
            (Choice(a), Choice(b)) => a == b,
            (Secret { account: a }, Secret { account: b }) => a == b,
            (Text, Text)
            | (Toggle, Toggle)
            | (List, List)
            | (Folder, Folder)
            | (File, File)
            | (Hotkey, Hotkey) => true,
            _ => false,
        }
    }
}

/// Scalar or string list that can be represented directly in TOML.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    /// Text, path, choice value, or accelerator.
    String(String),
    /// Signed TOML integer.
    Integer(i64),
    /// TOML floating-point number.
    Float(f64),
    /// Boolean flag.
    Bool(bool),
    /// Array of strings.
    List(Vec<String>),
}

/// Validate one field without echoing its contents in error messages.
/// Accelerator syntax, conflicts and platform registration are handled by the shell.
pub fn validate(schema: &SettingsSchema, key: &str, value: &SettingValue) -> Result<(), String> {
    use FieldKind as K;
    use SettingValue as V;
    let field = schema
        .fields
        .iter()
        .find(|field| field.key == key)
        .ok_or("Unknown setting")?;
    match (&field.kind, value) {
        (K::Text | K::Folder | K::Hotkey | K::Secret { .. }, V::String(_))
        | (K::Toggle, V::Bool(_))
        | (K::List, V::List(_)) => Ok(()),
        (K::File, V::String(s)) => validate_file_path(s),
        (K::Validated { check }, V::String(s)) => check(s),
        (K::Choice(options), V::String(s)) => options
            .iter()
            .any(|(v, _)| v == s)
            .then_some(())
            .ok_or_else(|| "Choose an available option".into()),
        (K::Number { min, max, integer }, v) => {
            let in_range = match v {
                // Round the bounds inward, never the input. Saturating casts to
                // i128 leave even out-of-range bounds beyond either i64 endpoint.
                V::Integer(n) => {
                    !min.is_nan()
                        && !max.is_nan()
                        && (min.ceil() as i128..=max.floor() as i128).contains(&i128::from(*n))
                }
                V::Float(n) if !integer => n.is_finite() && (*min..=*max).contains(n),
                _ if *integer => return Err("Expected an integer".into()),
                _ => return Err("Expected a number".into()),
            };
            if in_range {
                Ok(())
            } else {
                Err(format!("Enter a value between {min} and {max}"))
            }
        }
        _ => Err("Wrong value type for this setting".into()),
    }
}

/// A file path is empty (reset to the default), absolute, or ~/... .
/// The error never echoes the entered text.
fn validate_file_path(s: &str) -> Result<(), String> {
    const ERROR: &str = "Enter an absolute path or a path starting with ~/";
    if s.is_empty() {
        return Ok(());
    }
    if s.trim() != s || s.chars().any(char::is_control) {
        return Err(ERROR.into());
    }
    let accepted = s.strip_prefix("~/").is_some_and(|rest| !rest.is_empty())
        || (s.starts_with('/') && s.len() > 1);
    accepted.then_some(()).ok_or_else(|| ERROR.into())
}

/// Write a validated, non-secret setting to a table, retaining surrounding comments.
/// Callers must route credentials to the keychain instead.
pub fn set_value(table: &mut dyn TableLike, key: &str, value: &SettingValue) {
    let mut next = match value {
        SettingValue::String(s) => Value::from(s.as_str()),
        SettingValue::Integer(n) => Value::from(*n),
        SettingValue::Float(n) => Value::from(*n),
        SettingValue::Bool(b) => Value::from(*b),
        SettingValue::List(list) => Value::Array(list.iter().map(String::as_str).collect()),
    };
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        *next.decor_mut() = old.decor().clone();
        *old = next;
    } else {
        table.insert(key, Item::Value(next));
    }
}
