use super::{Settings, settings_schema};
use sigil_core::settings::{SettingValue as V, set_value, validate};
use tear_pbt::prelude::*;

// Obtain core's TOML document without a direct toml_edit dependency.
// Cancel before commit: no file or keychain writes.
fn section(fields: &[(&str, V)]) -> String {
    let mut text = None;
    let result = sigil_core::config_file::edit(std::path::Path::new(""), |doc| {
        for (key, value) in fields {
            set_value(doc.as_table_mut(), key, value);
        }
        text = Some(doc.to_string());
        Err("preview only".into())
    });
    assert!(matches!(
        result,
        Err(sigil_core::config_file::ConfigEditError::Edit(_))
    ));
    text.unwrap()
}

#[tear_pbt::test]
fn gif_section() {
    let cases = (
        gens::constant_from(["", "us", "US", "aB", "ZZ"]),
        gens::constant_from(["off", "low", "medium", "high"]),
        gens::constant_from([0, 1, 200, 4294967296, i64::MAX]),
        gens::constant_from(["", "fixture", "a\nb"]),
    );
    property(cases, |cx, (locale, filter, mb, key)| {
        cx.collect(filter);
        cx.collect(if locale.is_empty() {
            "unset"
        } else {
            "localized"
        });
        let s = settings_schema();
        assert_eq!(s.fields.len(), 4);
        let defaults = s
            .fields
            .iter()
            .map(|f| {
                validate(&s, &f.key, &f.default).unwrap();
                (f.key.as_str(), f.default.clone())
            })
            .collect::<Vec<_>>();
        assert!(toml::from_str::<Settings>(&section(&defaults)).unwrap() == Settings::default());
        let fields = [
            ("locale", V::String(locale.into())),
            ("content_filter", V::String(filter.into())),
            ("cache_max_mb", V::Integer(mb)),
            ("api_key", V::String(key.into())),
        ];
        for (k, v) in &fields {
            validate(&s, k, v).unwrap();
            assert!(validate(&s, &format!("{k}_"), v).is_err());
            for bad in [V::Bool(false), V::Float(1.), V::List(vec![])] {
                assert!(validate(&s, k, &bad).is_err());
            }
        }
        let got: Settings = toml::from_str(&section(&fields)).unwrap();
        assert_eq!(
            got.locale.as_deref(),
            (!locale.is_empty()).then_some(locale)
        );
        assert_eq!(got.api_key.as_deref(), (!key.is_empty()).then_some(key));
        assert_eq!(got.content_filter.as_str(), filter);
        assert_eq!(got.cache_max_mb, mb as u64);
        assert!(validate(&s, "cache_max_mb", &V::Integer(-1)).is_err());
        assert!(validate(&s, "content_filter", &V::String(filter.to_uppercase())).is_err());
        assert!(toml::from_str::<Settings>("unknown = 1").is_err());
    })
    .check();
}

#[tear_pbt::test]
fn locale_validation_agrees_with_plugin() {
    property(
        gens::constant_from(["a", "USA", "99", "é", " a", "a-", "中", "\n"]),
        |cx, locale| {
            cx.collect(if locale.is_ascii() {
                "ascii"
            } else {
                "unicode"
            });
            let v = V::String(locale.into());
            let accepted = validate(&settings_schema(), "locale", &v).is_ok();
            let parsed = toml::from_str::<Settings>(&section(&[("locale", v)]));
            assert!(
                !accepted || parsed.is_ok(),
                "validated locale refused: {locale:?}"
            );
            assert!(parsed.is_err(), "invalid locale accepted");
        },
    )
    .check();
}
