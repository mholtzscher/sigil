use super::header::{Argument, parse};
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
fn launcher_header_precedence() {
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
                "launcher first"
            } else {
                "raycast first"
            });
            let local =
                format!("{c} @launcher.title {title}\n{c} @launcher.refreshTime {seconds}s");
            let ray = format!("{c} @raycast.title old-title\n{c} @raycast.refreshTime 1h");
            let text = if first {
                format!("{local}\n{ray}")
            } else {
                format!("{ray}\n{local}")
            };
            let header = parse(&text).expect("valid header");
            assert_eq!(header.title, title, "launcher-title-round-trip");
            assert_eq!(
                header.refresh,
                Duration::from_secs(10),
                "launcher-refresh-floor"
            );
            let extra = format!(
                "{text}\n{c} @launcher.unknown{title} true\n{c} @raycast.unknown{title} false"
            );
            assert_eq!(parse(&extra), Ok(header), "unknown-keys-ignored");
        },
    )
    .check();
}

#[tear_pbt::test]
fn argument_json_is_atomic() {
    property((gens::constant_from(["text","password","dropdown","unknown"]),gens::string().max_len(20),gens::bool(),gens::constant_from(["","!",",",""])),|cx,(kind,label,optional,suffix)| {
        let json = serde_json::json!({"type":kind,"placeholder":label,"optional":optional,"data":[{"title":"A","value":"a"}]});
        let value = format!("{json}{suffix}");
        let result = parse(&format!("# @launcher.title T\n# @launcher.argument1 {value}"));
        match serde_json::from_str::<Argument>(&value) {
            Ok(arg) => {
                cx.collect(kind);
                assert_eq!(result.expect("valid argument").args,[arg],"complete-argument");
            }
            Err(_) => {
                cx.collect("rejected");
                assert_eq!(result,Err("invalid argument"),"reject-invalid-argument");
            }
        }
    }).check();
}
