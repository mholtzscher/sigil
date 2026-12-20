use super::{Output, Row};
use serde_json::value::RawValue;

#[cfg(test)]
mod props;

pub(super) fn run(input: &str) -> Output {
    // RawValue validates the whole document without converting numbers to floats.
    let raw = serde_json::from_str::<&RawValue>(input).map_err(|e| e.to_string())?;
    let mut spacing = Spacing::default();
    let mut tree = parse(&mut raw.get(), 0, &mut spacing)?;
    let mut rows = Vec::new();
    if let Node::Scalar(value) = tree {
        if let Ok(text) = serde_json::from_str::<String>(input) {
            let mut row = Row::new("Unstringified text", text);
            if serde_json::from_str::<&RawValue>(&row.value).is_ok() {
                row.language = Some("json");
            }
            rows.push(row);
        }
        rows.push(Row::json("Minified JSON", value));
        return Ok(rows);
    }
    let compact = tree.render("");
    let fits = |width| compact.len() + spacing.fixed + width * spacing.indents <= 256 * 1024;
    let two_spaces = fits(2);
    let four_spaces = fits(4);
    let tabs = fits(1);
    if two_spaces {
        rows.push(Row::json("Formatted JSON · 2 spaces", tree.render("  ")));
    }
    let quoted = serde_json::to_string(&compact).map_err(|e| e.to_string())?;
    rows.push(Row::json("Minified JSON", compact));
    if four_spaces {
        rows.push(Row::json("Formatted JSON · 4 spaces", tree.render("    ")));
    }
    if tabs {
        rows.push(Row::json("Formatted JSON · tabs", tree.render("\t")));
    }
    if two_spaces {
        tree.sort_keys();
        let sorted = tree.render("  ");
        if sorted != rows[0].value {
            rows.push(Row::json("Sorted keys", sorted));
        }
    }
    rows.push(Row::json("Stringified JSON", quoted));
    Ok(rows)
}

// Extra bytes over compact JSON: newlines and spaces after colons, plus
// one copy of the selected indent per nesting level on each new line.
#[derive(Default)]
struct Spacing {
    fixed: usize,
    indents: usize,
}

enum Node<'a> {
    Scalar(&'a str),
    Array(Vec<Self>),
    Object(Vec<(String, &'a str, Self)>),
}

// Separators are known to be valid. Consume only scalar tokens with serde
// so that deeply nested containers don't require repeated scans.
fn scalar<'a>(input: &mut &'a str) -> Result<&'a str, String> {
    let mut de = serde_json::Deserializer::from_str(input);
    let raw: &RawValue =
        serde::Deserialize::deserialize(&mut de).map_err(|e: serde_json::Error| e.to_string())?;
    *input = &input[raw.get().len()..];
    Ok(raw.get())
}

fn parse<'a>(input: &mut &'a str, depth: usize, spacing: &mut Spacing) -> Result<Node<'a>, String> {
    let open = input.as_bytes()[0];
    if !matches!(open, b'[' | b'{') {
        return scalar(input).map(Node::Scalar);
    }
    if depth == 64 {
        return Err("JSON nesting exceeds 64 levels".into());
    }
    *input = input[1..].trim_start();
    let mut array = Vec::new();
    let mut object = Vec::new();
    while !input.starts_with([']', '}']) {
        if open == b'{' {
            let key = scalar(input)?;
            let decoded = serde_json::from_str(key).unwrap_or_else(|_| key.to_owned());
            *input = input.trim_start()[1..].trim_start();
            object.push((decoded, key, parse(input, depth + 1, spacing)?));
        } else {
            array.push(parse(input, depth + 1, spacing)?);
        }
        *input = input.trim_start_matches([',', ' ', '\n', '\r', '\t']);
    }
    let count = object.len() + array.len();
    if count > 0 {
        spacing.fixed += count + 1 + object.len();
        spacing.indents += count * (depth + 1) + depth;
    }
    *input = &input[1..];
    Ok(if open == b'{' {
        Node::Object(object)
    } else {
        Node::Array(array)
    })
}

impl Node<'_> {
    fn sort_keys(&mut self) {
        match self {
            Self::Object(entries) => {
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                for (_, _, child) in entries {
                    child.sort_keys();
                }
            }
            Self::Array(items) => items.iter_mut().for_each(Self::sort_keys),
            Self::Scalar(_) => {}
        }
    }

    fn render(&self, indent: &str) -> String {
        let mut out = String::new();
        self.write(&mut out, indent, 0);
        out
    }

    fn write(&self, out: &mut String, indent: &str, depth: usize) {
        let newline = |out: &mut String, level| {
            if !indent.is_empty() {
                out.push('\n');
                for _ in 0..level {
                    out.push_str(indent);
                }
            }
        };
        let mut first = true;
        let mut entry = |out: &mut String, key: Option<&str>, child: &Self| {
            if !first {
                out.push(',');
            }
            first = false;
            newline(out, depth + 1);
            if let Some(key) = key {
                out.push_str(key);
                out.push_str(if indent.is_empty() { ":" } else { ": " });
            }
            child.write(out, indent, depth + 1);
        };
        let close = match self {
            Self::Scalar(text) => return out.push_str(text),
            Self::Array(items) => {
                out.push('[');
                for item in items {
                    entry(out, None, item);
                }
                ']'
            }
            Self::Object(entries) => {
                out.push('{');
                for (_, key, child) in entries {
                    entry(out, Some(key), child);
                }
                '}'
            }
        };
        if !first {
            newline(out, depth);
        }
        out.push(close);
    }
}
