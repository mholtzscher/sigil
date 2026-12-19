use super::{Settings, settings_schema};
use sigil_core::settings::{SettingValue as V, set_value, validate};
use tear_pbt::prelude::*;

// Clipboard has no TOML dependency. Reparse with core, then bridge the
// integer and string-array fields to Serde as in settings_schema_round_trips_toml.
fn decode(fields: &[(&str, V)]) -> Settings {
    let path = tempfile::NamedTempFile::new().unwrap();
    sigil_core::config_file::edit(path.path(), |doc| {
        for (key, v) in fields {
            set_value(doc.as_table_mut(), key, v);
        }
        Ok(())
    })
    .unwrap();
    let mut values = serde_json::Map::new();
    sigil_core::config_file::edit(path.path(), |doc| {
        for (k, item) in doc.iter() {
            let value = if let Some(n) = item.as_integer() {
                serde_json::Value::from(n)
            } else {
                item.as_array()
                    .unwrap()
                    .iter()
                    .map(|v| serde_json::Value::from(v.as_str().unwrap()))
                    .collect()
            };
            values.insert(k.to_owned(), value);
        }
        Ok(())
    })
    .unwrap();
    serde_json::from_value(values.into()).unwrap()
}

#[tear_pbt::test]
fn clipboard_section() {
    let n = || gens::constant_from([0, 1, 2, 30, 255, 65536, u32::MAX - 1, u32::MAX]);
    let apps = gens::vec(
        gens::constant_from(["", "a", "com.app", "a,b", "🔥", "\n", "\""]),
        0..=5,
    );
    property(
        (n(), n(), apps, gens::bool()),
        |cx, (age, count, apps, defaults)| {
            let s = settings_schema();
            assert_eq!(s.fields.len(), 3);
            for field in &s.fields {
                validate(&s, &field.key, &field.default).unwrap();
            }
            let apps: Vec<_> = apps.into_iter().map(String::from).collect();
            let fields = if defaults {
                cx.collect("defaults");
                s.fields
                    .iter()
                    .map(|f| (f.key.as_str(), f.default.clone()))
                    .collect::<Vec<_>>()
            } else {
                cx.collect(if count == 0 { "unlimited" } else { "limited" });
                cx.collect(if apps.is_empty() { "empty" } else { "apps" });
                vec![
                    ("max_age_days", V::Integer(age.into())),
                    ("max_entries", V::Integer(count.into())),
                    ("ignore_apps", V::List(apps.clone())),
                ]
            };
            for (k, v) in &fields {
                validate(&s, k, v).unwrap();
                assert!(validate(&s, &format!("{k}_"), v).is_err());
            }
            let got = decode(&fields);
            if defaults {
                let d = Settings::default();
                assert_eq!(
                    (got.max_age_days, got.max_entries, got.ignore_apps),
                    (d.max_age_days, d.max_entries, d.ignore_apps)
                );
            } else {
                assert_eq!(got.max_age_days, age);
                assert_eq!(got.max_entries, (count != 0).then_some(count));
                assert_eq!(got.ignore_apps, apps);
            }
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
            assert!(
                serde_json::from_value::<Settings>(serde_json::json!({"unknown":age})).is_err()
            );
        },
    )
    .check();
}
