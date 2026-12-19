use super::*;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn base64_round_trip() {
    property(gens::string_of(gens::char(), 0..=24), |_, input| {
        let rows = run(Operation::EncodeBase64, &input).unwrap();
        assert_eq!(rows.len(), 4);
        for (row, engine) in rows
            .iter()
            .zip([STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD])
        {
            assert_eq!(engine.decode(&row.value).unwrap(), input.as_bytes());
            let decoded = run(Operation::DecodeBase64, &row.value).unwrap();
            assert_eq!(decoded, [Row::new("Decoded text", &input)]);
        }
        let malformed = format!("{}!", rows[0].value);
        assert!(
            run(Operation::DecodeBase64, &malformed)
                .unwrap_err()
                .contains("Base64")
        );
        let binary = STANDARD.encode([&[0xff], input.as_bytes()].concat());
        assert!(
            run(Operation::DecodeBase64, &binary)
                .unwrap_err()
                .contains("UTF-8")
        );
    })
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
