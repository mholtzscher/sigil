use super::header::{Kind, parse};
use std::time::Duration;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn arbitrary_header_lines_do_not_panic() {
    let line = gens::tuple((
        gens::constant_from(["", "#", "//", "--"]),
        gens::bytes().max_len(48),
    ));
    property(gens::vec(line, 0..=64), |cx, lines| {
        if lines.len() == 64 {
            cx.collect("64 lines");
        }
        let mut text = String::new();
        for (prefix, bytes) in lines {
            text.push_str(prefix);
            text.push_str(&String::from_utf8_lossy(&bytes));
            text.push('\n');
        }
        let _ = parse(&text);
    })
    .check();
}

#[tear_pbt::test]
fn sigil_header_precedence() {
    property(
        (
            gens::constant_from(["#", "//", "--"]),
            gens::alphanumeric().min_len(1).max_len(24),
            gens::bool(),
            gens::u8_range(0..=9),
        ),
        |cx, (c, title, first, seconds)| {
            cx.collect(c);
            cx.collect(if first {
                "sigil first"
            } else {
                "raycast first"
            });
            let local = format!("{c} @sigil.title {title}\n{c} @sigil.refreshTime {seconds}s");
            let ray = format!("{c} @raycast.title old-title\n{c} @raycast.refreshTime 1h");
            let text = if first {
                format!("{local}\n{ray}")
            } else {
                format!("{ray}\n{local}")
            };
            let header = parse(&text).expect("valid header");
            assert_eq!(header.title, title, "sigil-title-round-trip");
            assert_eq!(
                header.refresh,
                Duration::from_secs(10),
                "sigil-refresh-floor"
            );
            let extra = format!(
                "{text}\n{c} @sigil.unknown{title} true\n{c} @raycast.unknown{title} false"
            );
            assert_eq!(parse(&extra), Ok(header), "unknown-keys-ignored");
        },
    )
    .check();
}

#[tear_pbt::test]
fn argument_json_is_atomic() {
    use sigil_core::FieldKind;
    let cases = (
        gens::constant_from(["text", "password", "dropdown", "unknown"]),
        gens::string().max_len(20),
        gens::bool(),
        gens::bool(),
        gens::bool(),
        gens::constant_from(["", "!", ",", ""]),
    );
    property(cases, |cx, (kind, label, optional, secure, local, suffix)| {
        cx.collect(kind);
        let json = serde_json::json!({"type":kind,"placeholder":label,"optional":optional,"secure":secure,"data":[{"title":"A","value":"a"},{"title":"B","value":"b"}]});
        let key = if local { "sigil" } else { "raycast" };
        let mut text = format!(
            "# @sigil.title T\n# @raycast.argument1 {{\"type\":\"text\"}}\n# @{key}.argument2 {json}{suffix}"
        );
        if local {
            text.push_str("\n# @raycast.argument2 invalid");
        }
        let result = parse(&text);
        if !suffix.is_empty() || kind == "unknown" {
            assert_eq!(result, Err("invalid argument"));
            return;
        }
        let script = super::Script {
            header: result.unwrap(),
            path: "/tmp/tool".into(),
            stamp: Default::default(),
            fingerprint: [0; 32],
        };
        let (normalized, field) = match kind {
            "dropdown" => (
                Kind::Dropdown,
                FieldKind::Dropdown(vec![("a".into(), "A".into()), ("b".into(), "B".into())]),
            ),
            "text" if !secure => (Kind::Text, FieldKind::Text),
            _ => (Kind::Password, FieldKind::Password),
        };
        assert_eq!(script.header.args[1].kind, normalized);
        let args = script.item(0).arguments;
        assert_eq!(args.len(), 2);
        assert_eq!(args[0].kind, FieldKind::Text);
        assert_eq!(args[0].placeholder, "Argument 1");
        assert_eq!(args[1].kind, field);
        assert_eq!(args[1].optional, optional);
        assert_eq!(
            args[1].placeholder,
            if label.is_empty() {
                "Argument 2"
            } else {
                &label
            }
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
