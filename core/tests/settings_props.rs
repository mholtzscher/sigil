use sigil_core::settings::{
    FieldKind as K, SettingField, SettingValue as V, SettingsSchema, set_value, validate,
};
use tear_pbt::prelude::*;
use toml_edit::DocumentMut;

fn field(key: &str, kind: K, default: V) -> SettingField {
    SettingField {
        key: key.into(),
        label: format!("Label {key}"),
        help: String::new(),
        kind,
        default,
    }
}
const WORDS: [&str; 10] = [
    "",
    " ",
    "a",
    "A",
    "Display",
    "⌘,",
    "not a shortcut",
    "x,y",
    "'\n\"\\",
    "private-canary",
];

#[tear_pbt::test]
fn schema_accepts_only_matching_values() {
    property(
        (
            gens::constant_from(WORDS),
            gens::vec(gens::constant_from(WORDS), 0..=4),
            gens::bool(),
        ),
        |cx, (s, rows, b)| {
            cx.collect(if s.is_empty() {
                "empty string"
            } else {
                "nonempty string"
            });
            cx.collect(if rows.is_empty() {
                "empty list"
            } else {
                "populated list"
            });
            let blank = V::String(String::new());
            let schema = SettingsSchema {
                fields: vec![
                    field("text", K::Text, blank.clone()),
                    field("folder", K::Folder, blank.clone()),
                    field("hotkey", K::Hotkey, blank.clone()),
                    field(
                        "secret",
                        K::Secret {
                            account: "plugin.secret".into(),
                        },
                        blank,
                    ),
                    field("toggle", K::Toggle, V::Bool(false)),
                    field("list", K::List, V::List(vec![])),
                    field(
                        "choice",
                        K::Choice(vec![
                            ("a".into(), "Display".into()),
                            ("".into(), "Off".into()),
                        ]),
                        V::String("a".into()),
                    ),
                    field("none", K::Choice(vec![]), V::String(String::new())),
                ],
            };
            for (value, keys) in [
                (
                    V::String(s.into()),
                    &["text", "folder", "hotkey", "secret"][..],
                ),
                (
                    V::List(rows.into_iter().map(String::from).collect()),
                    &["list"][..],
                ),
                (V::Bool(b), &["toggle"][..]),
                (V::Integer(0), &[][..]),
                (V::Float(1.), &[][..]),
            ] {
                for key in schema.fields.iter().map(|f| f.key.as_str()).chain([
                    "unknown",
                    "Label text",
                    "TEXT",
                ]) {
                    let allowed = keys.contains(&key)
                        || (key == "choice"
                            && matches!(&value,V::String(v) if v=="a"||v.is_empty()));
                    let result = validate(&schema, key, &value);
                    assert_eq!(result.is_ok(), allowed, "{key}: {value:?}");
                    if let Err(message) = result {
                        assert!(!message.contains("private-canary"), "redaction");
                    }
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn number(min: f64, max: f64, integer: bool) -> SettingsSchema {
    SettingsSchema {
        fields: vec![field(
            "n",
            K::Number { min, max, integer },
            V::Integer(min as i64),
        )],
    }
}

#[tear_pbt::test]
fn finite_inclusive_bounds_and_numeric_types() {
    property(
        (
            gens::i64_range(-5..=5),
            gens::i64_range(0..=5),
            gens::bool(),
        ),
        |cx, (lo, width, integer)| {
            cx.collect(if integer { "integer" } else { "real" });
            cx.collect(if width == 0 { "singleton" } else { "interval" });
            let hi = lo + width;
            let (a, b) = (lo as f64, hi as f64);
            let schema = number(a, b, integer);
            let accepts = |v| validate(&schema, "n", &v).is_ok();
            for i in [lo, hi] {
                assert!(accepts(V::Integer(i)), "inclusive {i}");
            }
            for x in [a, b, (a + b) / 2.] {
                assert_eq!(accepts(V::Float(x)), !integer, "float {x}");
            }
            for v in [
                V::Integer(lo - 1),
                V::Integer(hi + 1),
                V::Float(a.next_down()),
                V::Float(b.next_up()),
                V::String(lo.to_string()),
                V::List(vec![]),
                V::Bool(false),
            ] {
                assert!(!accepts(v.clone()), "invalid {v:?}");
            }
            let wide = number(-f64::INFINITY, f64::INFINITY, false);
            for x in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
                assert!(validate(&wide, "n", &V::Float(x)).is_err(), "nonfinite");
            }
            for v in [
                V::Float(f64::MAX),
                V::Float(f64::MIN),
                V::Integer(i64::MAX),
                V::Integer(i64::MIN),
            ] {
                assert!(validate(&wide, "n", &v).is_ok(), "finite");
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn large_integer_outside_exact_bound() {
    property(
        (gens::u32_range(53..=62), gens::bool(), gens::bool()),
        |cx, (shift, negative, integer)| {
            cx.collect(if negative { "below min" } else { "above max" });
            let bound = if negative {
                -(1i64 << shift)
            } else {
                1i64 << shift
            };
            let schema = number(bound as f64, bound as f64, integer);
            assert!(
                validate(&schema, "n", &V::Integer(bound)).is_ok(),
                "endpoint"
            );
            assert!(
                validate(&schema, "n", &V::Integer(bound + bound.signum())).is_err(),
                "outside singleton"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn successive_values_round_trip_with_decor() {
    let values = gens::constant_from([
        V::Integer(i64::MIN),
        V::Integer(i64::MAX),
        V::Float(-0.),
        V::Float(f64::MAX),
        V::Float(f64::from_bits(1)),
        V::Bool(true),
        V::Bool(false),
    ]);
    property(
        (
            gens::constant_from(WORDS),
            gens::vec(gens::constant_from(WORDS), 0..=5),
            gens::vec(values, 1..=5),
            gens::bool(),
        ),
        |cx, (s, rows, mut values, inline)| {
            cx.collect(if inline { "inline" } else { "table" });
            let source = if inline {
                "[other]\nt = { 'a.b'  =  0 , k = 42 } # tail\n"
            } else {
                "[other.t]\n# before\n'a.b'  =  0 # tail\nk = 42\n"
            };
            let mut doc = source.parse::<DocumentMut>().unwrap();
            values.push(V::String(s.into()));
            values.push(V::List(rows.into_iter().map(String::from).collect()));
            for v in values {
                let table = doc["other"]["t"].as_table_like_mut().unwrap();
                set_value(table, "a.b", &v);
                set_value(table, "new.key", &v);
                let encoded = doc.to_string();
                assert!(
                    encoded.contains("'a.b'  =  ")
                        && encoded.contains("# tail")
                        && (inline || encoded.contains("# before")),
                    "decor: {encoded}"
                );
                doc = encoded.parse().unwrap();
                let t = &doc["other"]["t"];
                assert_eq!(t["k"].as_integer(), Some(42), "neighbor");
                for key in ["a.b", "new.key"] {
                    let item = &t[key];
                    match &v {
                        V::String(s) => assert_eq!(item.as_str(), Some(s.as_str()), "string"),
                        V::Integer(n) => assert_eq!(item.as_integer(), Some(*n), "integer"),
                        V::Float(n) => assert_eq!(
                            item.as_float().map(f64::to_bits),
                            Some(n.to_bits()),
                            "float"
                        ),
                        V::Bool(b) => assert_eq!(item.as_bool(), Some(*b), "toggle"),
                        V::List(xs) => assert_eq!(
                            item.as_array()
                                .unwrap()
                                .iter()
                                .map(|x| x.as_str().unwrap())
                                .collect::<Vec<_>>(),
                            *xs,
                            "ordered strings"
                        ),
                    }
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
