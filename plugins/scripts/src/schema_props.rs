use super::{Settings, settings_schema};
use sigil_core::settings::{SettingValue as V, set_value, validate};
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn folder_list() {
    let paths = gens::vec(
        gens::constant_from([
            "", "a", "a/", "a//b", "../a", " /tmp ", "a,b", "🔥", "a\nb", "\\\"",
        ]),
        0..=6,
    );
    property(paths, |cx, paths| {
        let s = settings_schema();
        assert_eq!(s.fields.len(), 1);
        let f = &s.fields[0];
        assert_eq!(f.key, "extra_dirs");
        validate(&s, &f.key, &f.default).unwrap();
        let paths: Vec<_> = paths.into_iter().map(String::from).collect();
        cx.collect(match paths.len() {
            0 => "empty",
            1 => "one",
            _ => "many",
        });
        let v = V::List(paths.clone());
        validate(&s, &f.key, &v).unwrap();
        assert!(validate(&s, "extra_dir", &v).is_err());
        for bad in [
            V::String(paths.join(",")),
            V::Integer(0),
            V::Bool(false),
            V::Float(1.),
        ] {
            assert!(validate(&s, &f.key, &bad).is_err());
        }
        let mut doc = toml_edit::DocumentMut::new();
        for (value, expected) in [(&v, paths), (&f.default, vec![])] {
            set_value(doc.as_table_mut(), &f.key, value);
            let got: Settings = toml_edit::de::from_str(&doc.to_string()).unwrap();
            assert_eq!(
                got.extra_dirs
                    .into_iter()
                    .map(|p| p.into_os_string().into_string().unwrap())
                    .collect::<Vec<_>>(),
                expected
            );
        }
        assert!(Settings::default().extra_dirs.is_empty());
        set_value(doc.as_table_mut(), "extra_dir", &v);
        assert!(toml_edit::de::from_str::<Settings>(&doc.to_string()).is_err());
    })
    .check();
}
