use super::*;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn base64_round_trip() {
    let suffix = gens::constant_from(["", "\n\r\t", "\0", "\x7f", "\u{85}", "🦀"]);
    property(
        (gens::string_of(gens::char(), 0..=24), suffix),
        |_, (prefix, suffix)| {
            let text = format!("{prefix}{suffix}");
            let engines = [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD];
            let check = |input: &str, expected: Option<&str>| {
                let rows = run(Operation::Base64, input).unwrap();
                let encodings = if let Some(value) = expected {
                    assert_eq!(rows[0], Row::new("Decoded text", value));
                    &rows[1..]
                } else {
                    &rows[..]
                };
                let labels = [
                    "Standard",
                    "Standard (unpadded)",
                    "URL-safe",
                    "URL-safe (unpadded)",
                ];
                assert!(encodings.iter().map(|row| row.label).eq(labels));
                for (row, engine) in encodings.iter().zip(&engines) {
                    assert_eq!(engine.decode(&row.value).unwrap(), input.as_bytes());
                }
            };
            check(" \t\n", None);
            let forbidden = text
                .chars()
                .any(|c| matches!(c as u32, 0..=8 | 11..=12 | 14..=31 | 127..=159));
            for engine in &engines {
                let encoded = engine.encode(&text);
                check(
                    &format!(" {encoded}\n"),
                    (!text.is_empty() && !forbidden).then_some(text.as_str()),
                );
                check(&format!("{encoded}!"), None);
            }
            check(&STANDARD.encode([&[0xff], text.as_bytes()].concat()), None);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn case_word_boundaries() {
    let word = gens::constant_from([
        ("one", "One"),
        ("two", "Two"),
        ("café", "Café"),
        ("δelta", "Δelta"),
    ]);
    let separator = gens::constant_from([" ", "__", "-", "\n", "."]);
    property(
        (word.clone(), separator, word),
        |_, ((a, first), sep, (b, last))| {
            let input = format!("{a}{sep}{b}");
            let rows = run(Operation::ConvertCase, &input).unwrap();
            assert_eq!(
                rows,
                [
                    Row::new("camelCase", format!("{a}{last}")),
                    Row::new("PascalCase", format!("{first}{last}")),
                    Row::new("snake_case", format!("{a}_{b}")),
                    Row::new("SCREAMING_SNAKE_CASE", format!("{a}_{b}").to_uppercase()),
                    Row::new("kebab-case", format!("{a}-{b}")),
                    Row::new("Title Case", format!("{first} {last}")),
                    Row::new("lowercase", &input),
                    Row::new("UPPERCASE", input.to_uppercase()),
                ]
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
