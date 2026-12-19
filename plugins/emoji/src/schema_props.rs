use super::{Settings, settings_schema};
use sigil_core::settings::{SettingValue as V, set_value, validate};
use tear_pbt::prelude::*;

use super::SkinTone;
fn name(tone: SkinTone) -> &'static str {
    match tone {
        SkinTone::Default => "default",
        SkinTone::Light => "light",
        SkinTone::MediumLight => "medium-light",
        SkinTone::Medium => "medium",
        SkinTone::MediumDark => "medium-dark",
        SkinTone::Dark => "dark",
    }
}

#[tear_pbt::test]
fn tone_choices() {
    let tones = [
        "default",
        "light",
        "medium-light",
        "medium",
        "medium-dark",
        "dark",
    ];
    property(
        (
            gens::constant_from(tones),
            gens::constant_from(["", "LIGHT", "medium_dark", "unknown", "dark "]),
        ),
        |cx, (tone, bad)| {
            cx.collect(tone);
            let s = settings_schema();
            assert_eq!(s.fields.len(), 1);
            let f = &s.fields[0];
            assert_eq!(f.key, "skin_tone");
            let sigil_core::settings::FieldKind::Choice(options) = &f.kind else {
                panic!("expected choices")
            };
            assert_eq!(options.len(), tones.len());
            assert!(options.iter().all(|(key, _)| tones.contains(&key.as_str())));
            let mut doc = toml_edit::DocumentMut::new();
            for (v, expected) in [
                (&f.default, name(Settings::default().skin_tone)),
                (&V::String(tone.into()), tone),
            ] {
                validate(&s, &f.key, v).unwrap();
                set_value(doc.as_table_mut(), &f.key, v);
                let got: Settings = toml_edit::de::from_str(&doc.to_string()).unwrap();
                assert_eq!(name(got.skin_tone), expected);
            }
            for v in [
                V::Bool(false),
                V::Integer(0),
                V::Float(1.),
                V::List(vec![]),
                V::String(bad.into()),
            ] {
                assert!(validate(&s, &f.key, &v).is_err());
            }
            assert!(validate(&s, tone, &f.default).is_err());
            set_value(doc.as_table_mut(), tone, &f.default);
            assert!(toml_edit::de::from_str::<Settings>(&doc.to_string()).is_err());
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
