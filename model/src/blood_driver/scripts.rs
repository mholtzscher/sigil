//! Scripts header parity: generated script texts go to the real
//! Rust header parser (plugins/scripts/src/header.rs via #[path],
//! as in quicklinks) and to the guarded Blood driver scripts
//! route (native/shell/driver_scripts.blood -> sigil_scripts
//! .Header.parse). Always compare the whole projection: every
//! header field, serialized arguments (dropdown data as
//! [value,title] pairs), or the exact parse error string.
//! Synthetic text only: the driver parses, nothing is executed,
//! and no file or user data is touched.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

#[allow(dead_code)]
#[path = "../../../plugins/scripts/src/header.rs"]
mod header;

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
struct ArgOut {
    kind: String,
    placeholder: String,
    optional: bool,
    percent_encoded: bool,
    data: Vec<Vec<String>>,
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
struct HeaderOut {
    title: String,
    mode: String,
    schema: Option<u32>,
    package: Option<String>,
    description: Option<String>,
    icon: Option<String>,
    confirm: bool,
    cwd: Option<String>,
    refresh_secs: u64,
    args: Vec<ArgOut>,
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
struct Out {
    error: Option<String>,
    header: Option<HeaderOut>,
}

fn pick<T: Copy>(pool: &[T], seed: &mut usize) -> T {
    let value = pool[*seed % pool.len()];
    *seed /= pool.len();
    value
}

fn slot<'a>(pool: &[Option<&'a str>], seed: &mut usize) -> Option<&'a str> {
    pick(pool, seed)
}

const LEADS: [&str; 4] = ["", " ", "  \t", "\u{a0}"];
const PREFIXES: [&str; 7] = ["# ", "#", "// ", "//", "-- ", "--", "#\t"];
const NAMESPACES: [&str; 2] = ["sigil", "raycast"];
const GAPS: [&str; 4] = [" ", "  ", "\t", " \t "];
const FILLERS: [usize; 9] = [0, 1, 2, 60, 61, 62, 63, 64, 65];
const SEPARATORS: [&str; 2] = ["\n", "\r\n"];
const JUNK: [&str; 4] = ["echo hi", "# @sigil.title Late", "", "# ordinary comment"];

const TITLES: [Option<&str>; 8] = [
    Some("T"),
    None,
    Some(""),
    Some("My Script"),
    Some("café ☕"),
    Some("  padded  "),
    Some("T"),
    Some("x # y"),
];
const MODES: [Option<&str>; 10] = [
    Some("compact"),
    None,
    Some(""),
    Some("silent"),
    Some("fullOutput"),
    Some("inline"),
    Some("list"),
    Some("FULL"),
    Some("bogus"),
    Some("Compact"),
];
const SCHEMAS: [Option<&str>; 12] = [
    None,
    Some("1"),
    Some(""),
    Some("0"),
    Some("01"),
    Some("+1"),
    Some("4294967295"),
    Some("4294967296"),
    Some("-1"),
    Some("x"),
    Some("1.0"),
    Some("99999999999999999999999"),
];
const CONFIRMS: [Option<&str>; 8] = [
    None,
    Some("false"),
    Some(""),
    Some("true"),
    Some("True"),
    Some("yes"),
    Some("1"),
    Some(" true"),
];
const REFRESHES: [Option<&str>; 17] = [
    None,
    Some("1m"),
    Some(""),
    Some("0s"),
    Some("9s"),
    Some("10s"),
    Some("01m"),
    Some("1h"),
    Some("2d"),
    Some("5"),
    Some("s"),
    Some("1x"),
    Some("1m2s"),
    Some("+5s"),
    Some("18446744073709551615s"),
    Some("18446744073709551615d"),
    Some("9999999999999999999m"),
];
const TEXTVALS: [Option<&str>; 6] = [
    None,
    Some(""),
    Some("Tools"),
    Some("café"),
    Some("a b  c"),
    Some("/tmp/x y"),
];
const ARGUMENTS: [Option<&str>; 26] = [
    Some(r#"{"type":"text"}"#),
    None,
    Some(""),
    Some(r#"{"type":"text","placeholder":"Name?","optional":true,"percentEncoded":true}"#),
    Some(r#"{"type":"password"}"#),
    Some(r#"{"type":"text","secure":true}"#),
    Some(r#"{"type":"password","secure":false}"#),
    Some(r#"{"type":"dropdown","data":[{"title":"One","value":"1"},{"title":"Two","value":"2"}]}"#),
    Some(r#"{"type":"dropdown","data":[]}"#),
    Some(r#"{"type":"dropdown"}"#),
    Some(r#"{"type":"dropdown","data":[{"title":" ","value":"1"}]}"#),
    Some(r#"{"type":"dropdown","data":[{"title":"One","value":""}]}"#),
    Some(r#"{"type":"dropdown","secure":true,"data":[{"title":"One","value":"1"}]}"#),
    Some(r#"{"type":"multiline"}"#),
    Some(r#"{"type":"bogus"}"#),
    Some(r#"{}"#),
    Some("{"),
    Some("not json"),
    Some(r#"{"type":"text","type":"password"}"#),
    Some(r#"{"type":"text","unknown":123}"#),
    Some(r#"{"type":"text","placeholder":123}"#),
    Some(r#"{"type":"text","optional":"yes"}"#),
    Some(r#"{"type":"text","secure":"yes"}"#),
    Some(r#"{"type":"text","data":[{"title":"One"}]}"#),
    Some(r#"{"type":"text","placeholder":"\ud800x"}"#),
    Some(r#"{"type":"dropdown","data":[{"title":"café","value":"v\u00e9"}]}"#),
];

fn meta_line(seed: &mut usize, key: &str, value: Option<&str>) -> Option<String> {
    let value = value?;
    let lead = pick(&LEADS, seed);
    let prefix = pick(&PREFIXES, seed);
    let namespace = pick(&NAMESPACES, seed);
    let gap = pick(&GAPS, seed);
    Some(format!("{lead}{prefix}@{namespace}.{key}{gap}{value}"))
}

fn mode_text(mode: header::Mode) -> &'static str {
    match mode {
        header::Mode::Silent => "silent",
        header::Mode::Compact => "compact",
        header::Mode::Full => "fullOutput",
        header::Mode::Inline => "inline",
        header::Mode::List => "list",
    }
}

fn project(text: &str) -> Out {
    match header::parse(text) {
        Err(error) => Out {
            error: Some(error.to_string()),
            header: None,
        },
        Ok(header) => Out {
            error: None,
            header: Some(HeaderOut {
                title: header.title,
                mode: mode_text(header.mode).to_string(),
                schema: header.schema,
                package: header.package,
                description: header.description,
                icon: header.icon,
                confirm: header.confirm,
                cwd: header.cwd,
                refresh_secs: header.refresh.as_secs(),
                args: header
                    .args
                    .iter()
                    .map(|arg| {
                        let (kind, data) = match &arg.kind {
                            header::Kind::Text => ("text", Vec::new()),
                            header::Kind::Password => ("password", Vec::new()),
                            header::Kind::Dropdown => (
                                "dropdown",
                                arg.data
                                    .iter()
                                    .map(|row| vec![row.value.clone(), row.title.clone()])
                                    .collect(),
                            ),
                        };
                        ArgOut {
                            kind: kind.to_string(),
                            placeholder: arg.placeholder.clone(),
                            optional: arg.optional,
                            percent_encoded: arg.percent_encoded,
                            data,
                        }
                    })
                    .collect(),
            }),
        },
    }
}

#[tear_pbt::test]
fn blood_scripts_matches_rust_header() {
    property(
        (
            gens::tuple((
                gens::usize_range(0..=(FILLERS.len() - 1)),
                gens::usize_range(0..=(SEPARATORS.len() - 1)),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
            )),
            gens::tuple((
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=4095usize),
                gens::usize_range(0..=(JUNK.len() - 1)),
            )),
        ),
        |cx,
         (
            (
                filler_idx,
                sep_idx,
                title_seed,
                title2_seed,
                mode_seed,
                schema_seed,
                package_seed,
                description_seed,
            ),
            (
                icon_seed,
                cwd_seed,
                confirm_seed,
                refresh_seed,
                arg1_seed,
                arg2_seed,
                arg3_seed,
                junk_idx,
            ),
        )| {
            let mut lines: Vec<String> = (0..FILLERS[filler_idx])
                .map(|i| if i % 2 == 0 { "echo filler" } else { "" }.to_string())
                .collect();
            let mut seeds = [
                title_seed,
                title2_seed,
                mode_seed,
                schema_seed,
                package_seed,
                description_seed,
                icon_seed,
                cwd_seed,
                confirm_seed,
                refresh_seed,
                arg1_seed,
                arg2_seed,
                arg3_seed,
            ];
            let keys = [
                "title",
                "title",
                "mode",
                "schemaVersion",
                "packageName",
                "description",
                "icon",
                "currentDirectoryPath",
                "needsConfirmation",
                "refreshTime",
                "argument1",
                "argument2",
                "argument3",
            ];
            let pools: [&[Option<&str>]; 13] = [
                &TITLES, &TITLES, &MODES, &SCHEMAS, &TEXTVALS, &TEXTVALS, &TEXTVALS, &TEXTVALS,
                &CONFIRMS, &REFRESHES, &ARGUMENTS, &ARGUMENTS, &ARGUMENTS,
            ];
            for (idx, key) in keys.iter().enumerate() {
                let value = slot(pools[idx], &mut seeds[idx]);
                if let Some(line) = meta_line(&mut seeds[idx], key, value) {
                    lines.push(line);
                }
            }
            lines.push(JUNK[junk_idx].to_string());
            let text = lines.join(SEPARATORS[sep_idx]);
            let want = project(&text);
            cx.collect(want.error.as_deref().unwrap_or("ok"));
            let mut driver = Driver::open().expect("open driver");
            let got: Out = driver
                .request(serde_json::json!({
                    "event": "scripts",
                    "text": &text,
                }))
                .expect("scripts driver request");
            assert_eq!(got, want, "scripts header parity for {text:?}");
        },
    )
    // PBT_PROFILE=nightly outranks .runs() with 1000 cases.
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
