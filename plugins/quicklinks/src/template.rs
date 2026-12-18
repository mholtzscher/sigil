use jiff::{Zoned, fmt::strtime};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use uuid::Uuid;

const COMPONENT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[derive(Clone)]
enum Source {
    Argument(usize),
    Clipboard,
    Date(String),
    Uuid,
}

#[derive(Clone)]
enum Part {
    Text(String),
    Slot(Source, bool),
}

#[derive(Clone, Default)]
pub(super) struct Template {
    parts: Vec<Part>,
    pub arguments: Vec<(String, String)>,
    pub dynamic: bool,
    pub clipboard: bool,
}

impl Template {
    pub fn parse(mut text: &str) -> Result<Self, String> {
        let mut result = Self::default();
        while let Some(i) = text.find(['{', '}']) {
            if i > 0 {
                result.parts.push(Part::Text(text[..i].into()));
            }
            text = &text[i..];
            if text.starts_with('}') {
                return Err(format!("Unexpected }} in {text}"));
            }
            let (source, raw, remaining) =
                result.slot(text[1..].trim_start()).ok_or_else(|| {
                    if text.contains('}') {
                        format!("Invalid placeholder {text}")
                    } else {
                        format!("Unclosed placeholder {text}")
                    }
                })?;
            result.dynamic |= !matches!(source, Source::Argument(_));
            result.clipboard |= matches!(source, Source::Clipboard);
            result.parts.push(Part::Slot(source, raw));
            text = remaining;
        }
        if !text.is_empty() {
            result.parts.push(Part::Text(text.into()));
        }
        Ok(result)
    }

    fn slot<'a>(&mut self, body: &'a str) -> Option<(Source, bool, &'a str)> {
        let end = body
            .find(|c: char| c.is_whitespace() || matches!(c, '|' | '}'))
            .unwrap_or(body.len());
        let (kind, mut rest) = body.split_at(end);
        let (mut name, mut default, mut format) = (None, None, None);
        let raw = loop {
            let tail = rest.trim_start();
            if let Some(after) = tail.strip_prefix('}') {
                rest = after;
                break false;
            }
            if let Some(filter) = tail.strip_prefix('|') {
                rest = filter
                    .trim_start()
                    .strip_prefix("raw")?
                    .trim_start()
                    .strip_prefix('}')?;
                break true;
            }
            if tail.len() == rest.len() {
                return None;
            }
            let (key, value) = tail.split_once('=')?;
            let destination = match (kind, key.trim_end()) {
                ("argument", "name") => &mut name,
                ("argument", "default") => &mut default,
                ("date" | "time" | "datetime", "format") => &mut format,
                _ => return None,
            };
            let value = value.trim_start();
            let mut stream = serde_json::Deserializer::from_str(value).into_iter::<String>();
            if destination.replace(stream.next()?.ok()?).is_some() {
                return None;
            }
            rest = &value[stream.byte_offset()..];
        };
        let source = match kind {
            "query" | "argument" => {
                let name = if kind == "query" {
                    "query".to_string()
                } else {
                    name?
                };
                if name.trim().is_empty() {
                    return None;
                }
                let index = self
                    .arguments
                    .iter()
                    .position(|(n, _)| n == &name)
                    .unwrap_or_else(|| {
                        self.arguments.push((name, default.unwrap_or_default()));
                        self.arguments.len() - 1
                    });
                Source::Argument(index)
            }
            "clipboard" => Source::Clipboard,
            "uuid" => Source::Uuid,
            "date" | "time" | "datetime" => {
                let fmt = format.unwrap_or_else(|| {
                    match kind {
                        "date" => "%Y-%m-%d",
                        "time" => "%H:%M",
                        _ => "%Y-%m-%d %H:%M",
                    }
                    .into()
                });
                strtime::format(&fmt, &Zoned::UNIX_EPOCH).ok()?;
                Source::Date(fmt)
            }
            _ => return None,
        };
        Some((source, raw, rest))
    }

    pub fn favicon_origin(&self) -> Option<String> {
        // Compare the scheme and full authority, including userinfo omitted by origin().
        let probe = |sentinel: &str| {
            let mut text = String::new();
            for part in &self.parts {
                text.push_str(match part {
                    Part::Text(s) => s,
                    Part::Slot(..) => sentinel,
                });
            }
            let url = url::Url::parse(&text).ok()?;
            matches!(url.scheme(), "http" | "https").then_some(url)
        };
        let first = probe("a1")?;
        let second = probe("b2")?;
        (first[..url::Position::AfterPort] == second[..url::Position::AfterPort])
            .then(|| first.origin().ascii_serialization())
    }

    pub fn expand(&self, args: &[String], clipboard: &str) -> String {
        self.expand_with(args, clipboard, Zoned::now, Uuid::new_v4)
    }

    pub fn expand_with(
        &self,
        args: &[String],
        clipboard: &str,
        clock: impl Fn() -> Zoned,
        uuid: impl Fn() -> Uuid,
    ) -> String {
        let mut out = String::new();
        let mut now = None;
        let mut id = None;
        for part in &self.parts {
            match part {
                Part::Text(s) => out.push_str(s),
                Part::Slot(source, raw) => {
                    let formatted;
                    let value = match source {
                        Source::Argument(i) => &args[*i],
                        Source::Clipboard => clipboard,
                        Source::Date(fmt) => {
                            formatted = strtime::format(fmt, &*now.get_or_insert_with(&clock))
                                .expect("validated format");
                            &formatted
                        }
                        Source::Uuid => id.get_or_insert_with(|| uuid().to_string()).as_str(),
                    };
                    if *raw {
                        out.push_str(value);
                    } else {
                        out.extend(utf8_percent_encode(value, COMPONENT));
                    }
                }
            }
        }
        out
    }
}
