use super::{Settings, settings_schema};
use sigil_core::settings::{SettingValue as V, set_value, validate};
use tear_pbt::prelude::*;

fn section(fields: &[(&str, V)]) -> String {
    let mut doc = toml_edit::DocumentMut::new();
    for (key, value) in fields {
        set_value(doc.as_table_mut(), key, value);
    }
    doc.to_string()
}

#[test]
fn schema_defaults() {
    let schema = settings_schema();
    let fields: Vec<_> = schema
        .fields
        .iter()
        .map(|f| (f.key.as_str(), f.default.clone()))
        .collect();
    assert_eq!(
        fields,
        [
            ("token", V::String(String::new())),
            ("orgs", V::List(vec![])),
            ("refresh_minutes", V::Integer(15))
        ]
    );
    for (key, value) in &fields {
        validate(&schema, key, value).unwrap();
    }
    assert!(toml::from_str::<Settings>(&section(&fields)).unwrap() == Settings::default());
}

#[tear_pbt::test]
fn github_section() {
    let cases = (
        gens::constant_from(["", "fixture", "a\nb"]),
        gens::constant_from([
            "A",
            "9",
            "Org-1",
            "a--",
            "123456789012345678901234567890123456789",
        ]),
        gens::constant_from([5, 6, 15, 1439, 1440]),
    );
    property(cases, |_, (token, org, minutes)| {
        let schema = settings_schema();
        let fields = [
            ("token", V::String(token.into())),
            (
                "orgs",
                V::List(vec![org.into(), "Other".into(), org.to_ascii_lowercase()]),
            ),
            ("refresh_minutes", V::Integer(minutes)),
        ];
        for (key, value) in &fields {
            validate(&schema, key, value).unwrap();
            let unknown = format!("{key}_");
            assert!(validate(&schema, &unknown, value).is_err());
            assert!(toml::from_str::<Settings>(&section(&[(&unknown, value.clone())])).is_err());
        }
        let got: Settings = toml::from_str(&section(&fields)).unwrap();
        assert_eq!(got.token.as_deref(), (!token.is_empty()).then_some(token));
        assert_eq!(got.orgs, [org, "Other"]);
        assert_eq!(got.refresh_minutes, minutes as u64);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn invalid_settings() {
    let cases = (
        gens::constant_from([-1, 0, 4, 1441, i64::MAX]),
        gens::constant_from([
            "",
            "-org",
            "a_b",
            "a b",
            "é",
            "org/another",
            "1234567890123456789012345678901234567890",
        ]),
    );
    property(cases, |_, (minutes, org)| {
        let value = V::Integer(minutes);
        assert!(validate(&settings_schema(), "refresh_minutes", &value).is_err());
        assert!(toml::from_str::<Settings>(&section(&[("refresh_minutes", value)])).is_err());
        assert!(
            toml::from_str::<Settings>(&section(&[(
                "orgs",
                V::List(vec!["valid".into(), org.into()])
            )]))
            .is_err()
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
