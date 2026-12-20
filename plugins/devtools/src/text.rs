use super::{Operation, Output, Row};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};
use heck::{
    ToKebabCase, ToLowerCamelCase, ToShoutySnakeCase, ToSnakeCase, ToTitleCase, ToUpperCamelCase,
};

#[cfg(test)]
mod props;

const ENGINES: [(&str, base64::engine::GeneralPurpose); 4] = [
    ("Standard", STANDARD),
    ("Standard (unpadded)", STANDARD_NO_PAD),
    ("URL-safe", URL_SAFE),
    ("URL-safe (unpadded)", URL_SAFE_NO_PAD),
];

pub(super) fn decode(input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    ENGINES
        .iter()
        .find_map(|(_, engine)| engine.decode(input).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|text| {
            text.chars()
                .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        })
}

pub(super) fn run(op: Operation, input: &str) -> Output {
    match op {
        Operation::Base64 => {
            let mut rows = Vec::new();
            if let Some(text) = decode(input.trim()) {
                rows.push(Row::new("Decoded text", text));
            }
            rows.extend(ENGINES.map(|(label, engine)| Row::new(label, engine.encode(input))));
            Ok(rows)
        }
        Operation::ConvertCase => {
            let mut rows = vec![
                Row::new("camelCase", input.to_lower_camel_case()),
                Row::new("PascalCase", input.to_upper_camel_case()),
                Row::new("snake_case", input.to_snake_case()),
                Row::new("SCREAMING_SNAKE_CASE", input.to_shouty_snake_case()),
                Row::new("kebab-case", input.to_kebab_case()),
                Row::new("Title Case", input.to_title_case()),
                Row::new("lowercase", input.to_lowercase()),
                Row::new("UPPERCASE", input.to_uppercase()),
            ];
            rows.retain(|row| !row.value.is_empty());
            Ok(rows)
        }
        _ => unreachable!("expected a text operation"),
    }
}
