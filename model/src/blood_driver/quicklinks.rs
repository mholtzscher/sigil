//! Quicklinks driver parity: generated templates run through the
//! real Blood driver route and compared field-for-field with the
//! Rust template parser/expander at the driver's fixed instant
//! (2023-11-14T22:13:20Z) and UUID. Synthetic values only; no
//! network, live clock, or real clipboard reaches either side.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

#[allow(dead_code)]
#[path = "../../../plugins/quicklinks/src/template.rs"]
mod template;

#[derive(Debug, Deserialize, PartialEq, Eq, Default)]
struct Out {
    arguments: Vec<(String, String)>,
    error: Option<String>,
    dynamic: bool,
    clipboard: bool,
    expanded: Option<String>,
    origin: Option<String>,
}

const FIXED_UUID: &str = "123e4567-e89b-42d3-a456-426614174000";

fn fixed_zoned() -> jiff::Zoned {
    "2023-11-14T22:13:20+00:00[UTC]"
        .parse()
        .expect("fixed zoned")
}

fn fixed_uuid() -> uuid::Uuid {
    uuid::Uuid::parse_str(FIXED_UUID).expect("fixed uuid")
}

/// Scheme/authority variants: fixed, explicit port, credentials,
/// a slot in the subdomain, host, password, or port, a non-http
/// scheme, and a relative path. Slots in the authority must yield
/// no favicon origin on both sides.
const PREFIXES: [&str; 10] = [
    "https://example.com",
    "http://example.org:8443",
    "https://user:secret@example.com:8443",
    "https://{query}.example.com",
    "https://{argument name=\"host\"}",
    "https://user:{argument name=\"pw\"}@example.com",
    "https://example.com:{argument name=\"port\"}",
    "ftp://example.com",
    "",
    "https://example.com:443",
];

/// Path segments: plain, encoded and raw slots, repeated/shared
/// arguments, clipboard, repeated dates and UUIDs, custom and
/// Unicode formats, whitespace around tokens, quoted defaults
/// with JSON escapes, and literal Unicode.
const SEGMENTS: [&str; 26] = [
    "{query}",
    "{query | raw}",
    "{query|raw}",
    "{ query }",
    "{argument name=\"q\" default=\"café ☕\"}",
    "{argument name=\"q\"}",
    "{argument name=\"second\" default=\"São Paulo\" | raw}",
    "{argument name=\"query\"}",
    "{clipboard}",
    "{clipboard | raw}",
    "{date}",
    "{time}",
    "{datetime}",
    "{date format=\"%d.%m.%Y\"}",
    "{time format=\"%T\" | raw}",
    "{datetime format=\"%Y\"}",
    "{date}/{date}/{time}/{datetime}/{uuid}/{uuid}",
    "{uuid}",
    "plain-café",
    "{  argument   name = \"spaced\"   default = \"a b&c\"  }",
    r#"{argument name="esc" default="a\nb\t\"q\"\\\u00e9\u2615"}"#,
    "{date format=\"café %Y\"}",
    "{date format=\"café %Y\" | raw}",
    "{query}/{query | raw}/{argument name=\"q\"}",
    "",
    "{argument name=\"empty\" default=\"\"}",
];

const SUFFIXES: [&str; 3] = ["", "?q={query}", "?q={clipboard}#{uuid}"];

/// Malformed templates: unknown kinds, empty/unclosed/stray
/// braces, missing/blank/duplicate/wrongly-keyed settings,
/// non-string or unterminated JSON values, a bad raw filter, and
/// an invalid date format. The exact error string must match.
const MALFORMED: [&str; 25] = [
    "{unknown}",
    "{}",
    "{ }",
    "{query",
    "}",
    "https://example.com/}",
    "{argument}",
    "{argument name=\"\"}",
    "{argument name=\"  \"}",
    "{argument name=}",
    "{argument name=\"x\" name=\"y\"}",
    "{argument name=\"x\" bogus=\"y\"}",
    "{argument name='x'}",
    "{date format=\"%\"}",
    "{query | cooked}",
    "{query | raw extra}",
    "{clipboard default=\"x\"}",
    "{uuid format=\"%Y\"}",
    "{query name=\"x\"}",
    "{argument name=\"x\" default=123}",
    "{argument name=\"x\" default=\"unterminated}",
    "{{query}}",
    "{query}}",
    "{date format=\"%Y\" format=\"%d\"}",
    "{argument default=\"x\"}",
];

/// Argument/clipboard values: empty, spaces and reserved ASCII,
/// the unreserved set, percent signs, credentials punctuation,
/// tabs/newlines, and multibyte Unicode.
const VALUES: [&str; 10] = [
    "",
    "a",
    "a b&c/d?é☕",
    "café-._~Z09",
    "*!'()%",
    " São\tPaulo\n",
    "user@example.com:8443",
    "%20%2F%%",
    "☕東京",
    "p@ss:w/rd ?#[]",
];

#[tear_pbt::test]
fn blood_quicklinks_matches_rust_template() {
    property(
        (
            gens::usize_range(0..=6usize),
            gens::usize_range(0..=9usize),
            gens::usize_range(0..=25usize),
            gens::usize_range(0..=25usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=24usize),
            // arg_seed, clipboard index, and the extra-arg flag packed.
            gens::usize_range(0..=199usize),
        ),
        |cx, (mode, prefix, seg1, seg2, suffix, bad, packed)| {
            let (arg_seed, clip_idx, extra) = (packed % 10, packed / 10 % 10, packed >= 100);
            let text = if mode == 6 {
                MALFORMED[bad % MALFORMED.len()].to_string()
            } else {
                cx.collect("valid");
                format!(
                    "{}/{}/{}{}",
                    PREFIXES[prefix % PREFIXES.len()],
                    SEGMENTS[seg1 % SEGMENTS.len()],
                    SEGMENTS[seg2 % SEGMENTS.len()],
                    SUFFIXES[suffix % SUFFIXES.len()],
                )
            };
            if mode == 6 {
                cx.collect("malformed");
            }
            let clipboard = VALUES[clip_idx % VALUES.len()];
            // Rust expand_with indexes by argument position, so
            // supply at least as many values as the template
            // declares (plus one extra when generated).
            let parsed = template::Template::parse(&text);
            let count = parsed
                .as_ref()
                .map_or(2, |t| t.arguments.len() + usize::from(extra));
            let supplied: Vec<String> = (0..count)
                .map(|i| VALUES[(arg_seed + i) % VALUES.len()].to_string())
                .collect();
            let want = match parsed {
                Err(e) => Out {
                    error: Some(e),
                    ..Default::default()
                },
                Ok(t) => {
                    let expanded =
                        Some(t.expand_with(&supplied, clipboard, fixed_zoned, fixed_uuid));
                    let origin = t.favicon_origin();
                    Out {
                        arguments: t.arguments,
                        error: None,
                        dynamic: t.dynamic,
                        clipboard: t.clipboard,
                        expanded,
                        origin,
                    }
                }
            };
            let mut driver = Driver::open().expect("open driver");
            let got: Out = driver
                .request(serde_json::json!({
                    "event": "quicklinks",
                    "text": &text,
                    "args": supplied,
                    "clipboard": clipboard,
                }))
                .expect("quicklinks driver request");
            assert_eq!(got, want, "quicklinks parity for {text:?}");
        },
    )
    // PBT_PROFILE=nightly outranks .runs() with 1000 cases.
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
