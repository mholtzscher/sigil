use super::{Settings, settings_schema};
use sigil_core::settings::{SettingValue as V, validate};
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn links_are_editor_only() {
    property(
        (
            gens::constant_from([
                "links",
                "link",
                "name",
                "url",
                "keyword",
                "icon",
                "links.name",
                "",
            ]),
            gens::alphanumeric().max_len(8),
        ),
        |cx, (key, text)| {
            let s = settings_schema();
            assert!(s.fields.is_empty());
            assert!(Settings::default().links.is_empty());
            assert!(
                serde_json::from_str::<Settings>("{}")
                    .unwrap()
                    .links
                    .is_empty()
            );
            cx.collect(if key == "links" { "editor" } else { "unknown" });
            for v in [
                V::String(text.clone()),
                V::Bool(false),
                V::Integer(1),
                V::Float(0.),
                V::List(vec![text.clone()]),
            ] {
                assert!(validate(&s, key, &v).is_err());
            }
            let link = serde_json::json!({"name":text,"url":"https://example.org"});
            let mut section = serde_json::json!({"links":[link]});
            let parsed: Settings = serde_json::from_value(section.clone()).unwrap();
            assert_eq!(parsed.links.len(), 1);
            assert_eq!(parsed.links[0].name, text);
            section[key] = serde_json::Value::String(text);
            assert!(serde_json::from_value::<Settings>(section).is_err());
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
}
