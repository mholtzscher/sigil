//! DevTools driver parity: generated json/case/base64 inputs run
//! through the synthetic Blood driver and its ordered rows must
//! match the real Rust screen exactly (sensitive label, title,
//! subtitle, primary copy value, detail markdown, language).
//! Synthetic inputs only; no clipboard, network, or real services.

use super::*;
use serde::Deserialize;
use sigil_core::{CommandId, Effect, Plugin, PluginId, Registry, Run, Screen, Services};
use sigil_devtools::{Config, DevTools};
use std::{path::PathBuf, sync::Arc};
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("devtools");
const TOOLS: [&str; 3] = ["json", "case", "base64"];

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
struct RowOut {
    #[serde(default)]
    label: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    copy: Option<String>,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Out {
    error: Option<String>,
    #[serde(default)]
    rows: Vec<RowOut>,
}

struct Inline;
impl Services for Inline {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job()
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

/// Valid JSON documents: duplicate keys, exact numeric spelling,
/// string escapes (paired and unpaired surrogates), escaped keys.
const JSON: [&str; 23] = [
    "{\"z\":2,\"a\":1,\"a\":0}",
    "{\"b\":1,\"a\":2}",
    "{\"a\":2,\"b\":1}",
    "[]",
    "{}",
    "[1,2.50,1e10,1E+10,-0,0.100]",
    "{\"n\":1.2300e-09,\"m\":9007199254740993,\"big\":123456789012345678901234567890}",
    "\"a\\nb\\t\\\"q\\\" \\\\ \\u0041 \\u00e9 \\ud83d\\ude00\"",
    "\"plain text\"",
    "\"{\\\"a\\\":1}\"",
    "\"42\"",
    "42",
    "2.50",
    "true",
    "null",
    "{\"x\":[true,false,null,{\"y\":\"z\"}],\"a\":\"\\u00e9\"}",
    "{\"\\u0062\":1,\"\\u0061\":2}",
    "{\"\\ud800\":1,\"a\":2}",
    "\"\\ud800x\"",
    "[[[[1]]],{\"a\":{\"b\":{\"c\":[1,2]}}}]",
    "  { \"a\" : 1 }  ",
    "\"\\u00E9\\u00e9\"",
    "{\"\":1,\"\\n\":2}",
];

const CASE: [&str; 24] = [
    "hello",
    "HTTP",
    "XMLHttp",
    "café",
    "straße",
    "İ",
    "ı",
    "ΣΣ",
    "ǅ",
    "ﬀ",
    "ABCDef",
    "snake_case",
    "kebab-case",
    "camelCase",
    "naïve",
    "Œuvre",
    "ﬁle",
    "x9Y",
    "123",
    "a",
    "ǈub",
    "ΑΣΑ",
    "Ωω",
    "ﬀi",
];
const SEPS: [&str; 5] = [" ", "_", "-", "", "."];

const B64: [&str; 20] = [
    "hi",
    "hello world",
    "café",
    "☃ snowman",
    "😀 x",
    "aGk=",
    "aGVsbG8=",
    "aGVsbG8",
    "YQ==",
    "YWI=",
    "YWJj",
    "YQ",
    "AB",
    "++//",
    "____",
    "+/+/",
    "-_-_",
    "",
    "====",
    "aGVsbG8gd29ybGQ=",
];
const WRAPS: [&str; 5] = ["", " ", "\t", "\n", "  "];

fn text_for(tool: usize, a: usize, b: usize, c: usize) -> String {
    match tool {
        0 => {
            let base = JSON[a % JSON.len()];
            match b % 3 {
                1 => format!("[{base}]"),
                2 => format!("{{\"k\":{base}}}"),
                _ => base.to_string(),
            }
        }
        1 => {
            let pieces = [
                CASE[a % CASE.len()],
                CASE[b % CASE.len()],
                CASE[c % CASE.len()],
            ];
            pieces[..=a % 3].join(SEPS[(a + b) % SEPS.len()])
        }
        _ => {
            let wrap = WRAPS[b % WRAPS.len()];
            format!("{wrap}{}{wrap}", B64[a % B64.len()])
        }
    }
}

fn rust_rows(tool: &'static str, text: &str) -> Vec<RowOut> {
    let plugin = Arc::new(DevTools::new(Config::default()));
    let registry = Registry::new(
        vec![plugin.clone() as Arc<dyn Plugin>],
        Arc::new(Inline) as Arc<dyn Services>,
    )
    .expect("devtools registry");
    let host = registry.host(ID);
    let mut view = plugin
        .open(&CommandId(tool), host)
        .unwrap_or_else(|| panic!("devtools open {tool}"));
    view.set_query(text);
    view.poll();
    let Screen::List { sections } = view.screen() else {
        panic!("devtools {tool} expected list screen");
    };
    let mut rows = Vec::new();
    for section in sections {
        for item in &section.items {
            let copy = match &item.actions.primary().run {
                Run::Effect(Effect::Copy(clip)) => clip.text.clone(),
                _ => None,
            };
            rows.push(RowOut {
                label: item.sensitive.clone().unwrap_or_default(),
                title: item.title.clone(),
                subtitle: item.subtitle.clone(),
                copy,
                detail: view
                    .detail(&item.key)
                    .map(|d| d.markdown)
                    .unwrap_or_default(),
                language: view.detail_language(&item.key).map(str::to_owned),
            });
        }
    }
    rows
}

#[tear_pbt::test]
fn blood_devtools_driver_matches_rust_screen() {
    let input_gen = gens::tuple((
        gens::usize_range(0..=2usize),
        gens::usize_range(0..=31usize),
        gens::usize_range(0..=31usize),
        gens::usize_range(0..=31usize),
    ));
    property(input_gen, |_cx, (tool_i, a, b, c)| {
        let tool = TOOLS[tool_i % TOOLS.len()];
        let text = text_for(tool_i % TOOLS.len(), a, b, c);
        let mut d = Driver::open().expect("open devtools driver");
        let out: Out = d
            .request(serde_json::json!({"event": "devtools", "tool": tool, "text": text}))
            .expect("devtools driver request");
        assert_eq!(
            out.error.as_deref(),
            None,
            "driver error for {tool} {text:?}"
        );
        assert_eq!(
            out.rows,
            rust_rows(tool, &text),
            "devtools rows match Rust screen for {tool} {text:?}"
        );
    })
    .example((0, 0, 0, 0))
    .example((0, 5, 0, 0))
    .example((0, 7, 0, 0))
    .example((0, 18, 0, 0))
    .example((2, 5, 0, 0))
    .runs(40)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
