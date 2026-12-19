use super::{Settings, settings_schema, tests::decode_settings};
use sigil_core::settings::{SettingValue as V, validate};
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn clipboard_section() {
    let age = gens::constant_from([0, 1, 2, 29, 31, 255, 65536, u32::MAX - 1, u32::MAX]);
    let count = gens::constant_from([0, 1, 2, 30, 255, 65536, u32::MAX - 1, u32::MAX]);
    let apps = gens::vec(
        gens::constant_from(["", "a", "com.app", "a,b", "🔥", "\n", "\""]),
        0..=5,
    );
    property((age, count, apps), |cx, (age, count, apps)| {
        let s = settings_schema();
        assert_eq!(s.fields.len(), 3);
        let apps: Vec<_> = apps.into_iter().map(String::from).collect();
        cx.collect(if count == 0 { "unlimited" } else { "limited" });
        cx.collect(if apps.is_empty() { "empty" } else { "apps" });
        let fields = [
            ("max_age_days", V::Integer(age.into())),
            ("max_entries", V::Integer(count.into())),
            ("ignore_apps", V::List(apps.clone())),
        ];
        for (k, v) in &fields {
            validate(&s, k, v).unwrap();
            assert!(validate(&s, &format!("{k}_"), v).is_err());
        }
        let got = decode_settings(&fields);
        assert_eq!(got.max_age_days, age);
        assert_eq!(got.max_entries, (count != 0).then_some(count));
        assert_eq!(got.ignore_apps, apps);
        for key in ["max_age_days", "max_entries"] {
            for bad in [
                V::Integer(-1),
                V::Integer(i64::from(u32::MAX) + 1),
                V::Float(age.into()),
                V::String(count.to_string()),
                V::Bool(false),
                V::List(vec![]),
            ] {
                assert!(validate(&s, key, &bad).is_err(), "{key}: {bad:?}");
            }
        }
        assert!(validate(&s, "ignore_apps", &V::String("app".into())).is_err());
        assert!(serde_json::from_value::<Settings>(serde_json::json!({"unknown":age})).is_err());
    })
    .runs(64)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
