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

pub(super) fn run(op: Operation, input: &str) -> Output {
    match op {
        Operation::EncodeBase64 => Ok(vec![
            Row::new("Standard", STANDARD.encode(input)),
            Row::new("Standard (unpadded)", STANDARD_NO_PAD.encode(input)),
            Row::new("URL-safe", URL_SAFE.encode(input)),
            Row::new("URL-safe (unpadded)", URL_SAFE_NO_PAD.encode(input)),
        ]),
        Operation::DecodeBase64 => {
            let text = input.trim();
            let bytes = [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD]
                .iter()
                .find_map(|engine| engine.decode(text).ok())
                .ok_or("Invalid Base64. Check the alphabet and trailing = padding.")?;
            let decoded = String::from_utf8(bytes)
                .map_err(|_| "Decoded bytes aren't UTF-8. Enter Base64 for UTF-8 text.")?;
            Ok(vec![Row::new("Decoded text", decoded)])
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
