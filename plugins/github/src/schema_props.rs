use super::{FieldKind, GitHub, Settings, settings_schema, sync::State};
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
    assert_eq!(
        schema
            .fields
            .iter()
            .map(|f| f.kind.clone())
            .collect::<Vec<_>>(),
        [
            FieldKind::Secret {
                account: "github.token".into()
            },
            FieldKind::List,
            FieldKind::Number {
                min: 5.,
                max: 1440.,
                integer: true
            },
        ]
    );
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
        gens::constant_from([
            None,
            Some(""),
            Some(" \t\u{2003}"),
            Some(" fixture "),
            Some("a\nb"),
        ]),
        gens::vec(
            gens::constant_from(["A", "a", " a ", "", "\t\u{2003}", "a b", "a\nb", "é", " É "]),
            0..=6,
        ),
        gens::constant_from([5, 6, 15, 1439, 1440]),
    );
    property(cases, |cx, (token, orgs, minutes)| {
        let mut fields = vec![
            (
                "orgs",
                V::List(orgs.iter().copied().map(String::from).collect()),
            ),
            ("refresh_minutes", V::Integer(minutes)),
        ];
        if let Some(s) = token {
            fields.push(("token", V::String(s.into())));
        }
        let schema = settings_schema();
        for (key, value) in &fields {
            validate(&schema, key, value).unwrap();
        }
        let got: Settings = toml::from_str(&section(&fields)).unwrap();
        assert_eq!(got.token.as_deref(), token.filter(|s| !s.is_empty()));
        assert_eq!(got.refresh_minutes, minutes as u64);

        let inputs = orgs.iter().map(|s| s.trim());
        let mut previous = None;
        for (i, name) in got.orgs.iter().enumerate() {
            assert!(!name.is_empty(), "blank organization");
            assert_eq!(name, name.trim(), "untrimmed organization");
            assert!(
                !got.orgs[..i]
                    .iter()
                    .any(|other| other.eq_ignore_ascii_case(name)),
                "duplicate organization"
            );
            let first = inputs
                .clone()
                .position(|input| input.to_lowercase() == name.to_lowercase())
                .expect("organization absent from inputs");
            assert_eq!(name, orgs[first].trim(), "first spelling");
            assert!(previous.is_none_or(|pos| pos < first), "organization order");
            previous = Some(first);
        }
        let nonblank = inputs.clone().filter(|s| !s.is_empty());
        for input in nonblank.clone() {
            assert!(
                got.orgs
                    .iter()
                    .any(|name| name.to_lowercase() == input.to_lowercase()),
                "missing organization {input:?}"
            );
        }
        let count = nonblank.count();
        if count < orgs.len() {
            cx.collect("blank");
        }
        if count > got.orgs.len() {
            cx.collect("duplicate");
        }
        let trimmed = token.unwrap_or_default().trim();
        cx.collect(if trimmed.is_empty() {
            "missing"
        } else {
            "configured"
        });
        assert_eq!(got.token().unwrap_or_default(), trimmed);
        assert_eq!(
            matches!(&*GitHub::new(got).0.state(), State::NoToken),
            trimmed.is_empty()
        );
    })
    .example((None, vec![" A ", "a b", " a "], 15))
    .example((None, vec!["", "\t\u{2003}"], 15))
    .cover("blank", 1.)
    .cover("duplicate", 2.)
    .cover("missing", 5.)
    .cover("configured", 5.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn mixed_settings() {
    let cases = (
        gens::constant_from([
            None,
            Some(V::String(" ".into())),
            Some(V::String("x".into())),
            Some(V::Bool(true)),
            Some(V::Integer(1)),
        ]),
        gens::constant_from([
            None,
            Some(V::List(vec![])),
            Some(V::List(vec!["A".into(), "a".into()])),
            Some(V::String("A".into())),
            Some(V::Bool(false)),
        ]),
        gens::constant_from([
            None,
            Some(V::Integer(-1)),
            Some(V::Integer(0)),
            Some(V::Integer(4)),
            Some(V::Integer(5)),
            Some(V::Integer(1440)),
            Some(V::Integer(1441)),
            Some(V::Integer(i64::MAX)),
            Some(V::Float(5.)),
            Some(V::Float(5.5)),
            Some(V::String("15".into())),
        ]),
        gens::constant_from([
            None,
            None,
            None,
            Some("token_"),
            Some("org"),
            Some("refresh"),
        ]),
    );
    property(cases, |cx, (token, orgs, minutes, unknown)| {
        let schema = settings_schema();
        let mut fields = Vec::new();
        let mut valid = true;
        for (key, value) in [
            ("token", token),
            ("orgs", orgs),
            ("refresh_minutes", minutes),
            (unknown.unwrap_or_default(), unknown.map(|_| V::Bool(true))),
        ] {
            let Some(value) = value else { continue };
            let expected = matches!(
                (key, &value),
                ("token", V::String(_))
                    | ("orgs", V::List(_))
                    | ("refresh_minutes", V::Integer(5..=1440))
            );
            assert_eq!(validate(&schema, key, &value).is_ok(), expected, "{key}");
            let field = (key, value);
            assert_eq!(
                toml::from_str::<Settings>(&section(std::slice::from_ref(&field))).is_ok(),
                expected,
                "{key}"
            );
            valid &= expected;
            fields.push(field);
        }
        cx.collect(if valid { "accepted" } else { "rejected" });
        assert_eq!(toml::from_str::<Settings>(&section(&fields)).is_ok(), valid);
    })
    .cover("accepted", 0.1)
    .cover("rejected", 10.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
