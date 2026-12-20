use serde::Deserialize;
use std::{collections::HashMap, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Silent,
    Compact,
    Full,
    Inline,
    List,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Password,
    Dropdown,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct OptionData {
    pub title: String,
    pub value: String,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Argument {
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub percent_encoded: bool,
    #[serde(default)]
    pub data: Vec<OptionData>,
}

#[derive(Deserialize)]
struct RawArgument {
    #[serde(default)]
    secure: bool,
    #[serde(flatten)]
    argument: Argument,
}

#[derive(Debug, PartialEq)]
pub struct Header {
    pub schema: Option<u32>,
    pub title: String,
    pub mode: Mode,
    pub package: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub args: Vec<Argument>,
    pub confirm: bool,
    pub cwd: Option<String>,
    pub refresh: Duration,
}

fn refresh(value: &str) -> Option<Duration> {
    let split = value.find(|c: char| !c.is_ascii_digit())?;
    let (count, unit) = value.split_at(split);
    let factor = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return None,
    };
    let seconds = count.parse::<u64>().ok()?.checked_mul(factor)?;
    Some(Duration::from_secs(seconds.max(10)))
}

pub fn parse(text: &str) -> Result<Header, &'static str> {
    let mut ray = HashMap::new();
    let mut local = HashMap::new();
    for line in text.lines().take(64) {
        let Some(comment) = ["#", "//", "--"]
            .iter()
            .find_map(|prefix| line.trim_start().strip_prefix(prefix))
        else {
            continue;
        };
        let comment = comment.trim_start();
        let (map, rest) = if let Some(rest) = comment.strip_prefix("@sigil.") {
            (&mut local, rest)
        } else if let Some(rest) = comment.strip_prefix("@raycast.") {
            (&mut ray, rest)
        } else {
            continue;
        };
        let (key, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        map.insert(key, value.trim());
    }
    ray.extend(local);
    let get = |key: &str| ray.get(key).copied().filter(|v| !v.is_empty());
    let title = get("title").ok_or("missing title")?.to_owned();
    let mode = match get("mode").unwrap_or("compact") {
        "silent" => Mode::Silent,
        "compact" => Mode::Compact,
        "fullOutput" => Mode::Full,
        "inline" => Mode::Inline,
        "list" => Mode::List,
        _ => return Err("invalid mode"),
    };
    let mut args = vec![];
    for (i, key) in ["argument1", "argument2", "argument3"].iter().enumerate() {
        if let Some(value) = ray.get(key) {
            if i != args.len() {
                return Err("missing preceding argument");
            }
            let mut raw: RawArgument =
                serde_json::from_str(value).map_err(|_| "invalid argument")?;
            if raw.secure && raw.argument.kind == Kind::Text {
                raw.argument.kind = Kind::Password;
            }
            let arg = &raw.argument;
            if arg.kind == Kind::Dropdown
                && (arg.data.is_empty()
                    || arg
                        .data
                        .iter()
                        .any(|row| row.title.trim().is_empty() || row.value.is_empty()))
            {
                return Err("invalid dropdown");
            }
            args.push(raw.argument);
        }
    }
    Ok(Header {
        title,
        mode,
        args,
        schema: get("schemaVersion")
            .map(str::parse)
            .transpose()
            .map_err(|_| "invalid schemaVersion")?,
        package: get("packageName").map(str::to_owned),
        description: get("description").map(str::to_owned),
        icon: get("icon").map(str::to_owned),
        cwd: get("currentDirectoryPath").map(str::to_owned),
        confirm: ray
            .get("needsConfirmation")
            .unwrap_or(&"false")
            .parse()
            .map_err(|_| "invalid needsConfirmation")?,
        refresh: refresh(get("refreshTime").unwrap_or("1m")).ok_or("invalid refreshTime")?,
    })
}
