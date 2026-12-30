//! Processes driver parity: generated synthetic rows go to the
//! real rust view::items and to the Blood driver processes route
//! (native/shell/driver_processes.blood -> sigil_processes.items)
//! and the projected items must match field-for-field, in order.
//! Rows are supplied in order: neither side re-sorts or dedupes
//! ports here (that is scan/order_rows, not items). The local
//! scan module is synthetic only; scan/signal/live_start panic
//! so no real process is ever probed or signaled in test.

use super::*;
use serde::{Deserialize, Serialize};
use sigil_core::{Accessory, Effect, Item, Run};
use tear_pbt::prelude::*;

#[allow(dead_code)]
mod scan {
    #[derive(Clone, Debug)]
    pub struct Row {
        pub pid: u32,
        pub start: u64,
        pub name: String,
        pub executable: String,
        pub command: String,
        pub ports: Vec<u16>,
        pub memory: u64,
    }

    impl Row {
        pub fn label(&self) -> String {
            format!("{} ({})", self.name, self.pid)
        }

        pub fn live_start(&self) -> Result<Option<u64>, String> {
            panic!("synthetic rows only: live_start must not probe a real process")
        }

        pub fn signal(&self, _force: bool) -> Result<(), String> {
            panic!("synthetic rows only: signal must not signal a real process")
        }
    }

    pub fn scan(_exclude: u32) -> Result<Vec<Row>, String> {
        panic!("synthetic rows only: scan must not enumerate real processes")
    }
}

#[allow(dead_code)]
#[path = "../../../plugins/processes/src/view.rs"]
mod view;

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct ItemOut {
    key: String,
    title: String,
    subtitle: String,
    accessories: Vec<String>,
    actions: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Out {
    error: Option<String>,
    items: Vec<ItemOut>,
}

const CANARY: &str = "hunter2canarysecret";
const NAMES: [&str; 11] = [
    "Widget",
    "widget",
    "WIDget",
    "Worker",
    "worker",
    "cafe\u{301}",
    "CAFÉ",
    "東京",
    "Alpha",
    "w",
    "",
];
const COMMANDS: [&str; 7] = [
    "widget",
    "worker --flag",
    "/usr/bin/café --serve",
    "東京 --server",
    "alpha",
    "",
    "worker --token hunter2canarysecret",
];
const EXECUTABLES: [&str; 6] = [
    "/usr/bin/widget",
    "/usr/bin/alpha",
    "/bin/café",
    "/bin/東京",
    "widget",
    "",
];
const PIDS: [u32; 8] = [0, 7, 80, 443, 8080, 4242, 42, 65535];
const STARTS: [u64; 4] = [0, 5, 99, 123];
const PORTSETS: [&[u16]; 8] = [
    &[],
    &[80],
    &[8080],
    &[443, 80],
    &[80, 80],
    &[0],
    &[65535],
    &[4242],
];
const MEMORY: [u64; 8] = [
    0,
    999,
    1_000,
    999_999,
    1_000_000,
    1_500_000,
    65_536,
    u64::MAX,
];
const QUERIES: [&str; 33] = [
    "",
    " ",
    "  \t\n ",
    "  wid  ",
    "\u{a0}wid\u{a0}",
    "wid",
    "WID",
    "Widget",
    "wrkr",
    "wkr",
    "café",
    "CAFÉ",
    "cafe\u{301}",
    "東京",
    "東",
    "alp",
    "hunter2canarysecret",
    "canary",
    "secret",
    "--token",
    "zzzzz",
    ":80",
    "80",
    ":080",
    "0042",
    ":0008080",
    "0",
    ":0",
    "4242",
    ":4242",
    "4294967296",
    "9999999999999999999999999",
    ":",
];

fn pick<T: Copy>(pool: &[T], seed: &mut usize) -> T {
    let value = pool[*seed % pool.len()];
    *seed /= pool.len();
    value
}

fn row(seed: usize) -> scan::Row {
    let mut seed = seed;
    scan::Row {
        pid: pick(&PIDS, &mut seed),
        start: pick(&STARTS, &mut seed),
        name: pick(&NAMES, &mut seed).to_string(),
        executable: pick(&EXECUTABLES, &mut seed).to_string(),
        command: pick(&COMMANDS, &mut seed).to_string(),
        ports: pick(&PORTSETS, &mut seed).to_vec(),
        memory: pick(&MEMORY, &mut seed),
    }
}

fn project(item: &Item) -> ItemOut {
    // The driver route only sends accessories and action runs;
    // pin the real action titles here so term/kill/Copy PID
    // payloads cannot silently trade places.
    let titles: Vec<&str> = item.actions.iter().map(|a| a.title.as_ref()).collect();
    assert_eq!(titles, ["Terminate Process", "Force Kill", "Copy PID"]);
    ItemOut {
        key: item.key.as_str().to_string(),
        title: item.title.clone(),
        subtitle: item.subtitle.clone().unwrap_or_default(),
        accessories: item
            .accessories
            .iter()
            .map(|a| match a {
                Accessory::Text(s) | Accessory::Tag(s) => s.clone(),
            })
            .collect(),
        actions: item
            .actions
            .iter()
            .filter_map(|a| match &a.run {
                Run::Plugin(payload) => Some(payload.0.to_string()),
                Run::Effect(Effect::Copy(clip)) => clip.text.clone(),
                _ => None,
            })
            .collect(),
    }
}

#[tear_pbt::test]
fn blood_processes_matches_rust_view_items() {
    property(
        (
            gens::usize_range(0..=5usize),
            gens::usize_range(0..=(QUERIES.len() - 1)),
            gens::usize_range(0..=8191usize),
            gens::usize_range(0..=8191usize),
            gens::usize_range(0..=8191usize),
            gens::usize_range(0..=8191usize),
            gens::usize_range(0..=8191usize),
        ),
        |cx, (count, query_idx, s0, s1, s2, s3, s4)| {
            let seeds = [s0, s1, s2, s3, s4];
            let rows: Vec<scan::Row> = seeds[..count].iter().map(|s| row(*s)).collect();
            let query = QUERIES[query_idx];
            let trimmed = query.trim();
            cx.collect(if trimmed.is_empty() {
                "blank"
            } else if trimmed.starts_with(':')
                || trimmed.as_bytes().first().is_some_and(u8::is_ascii_digit)
            {
                "exact"
            } else {
                "fuzzy"
            });
            let want = Out {
                error: None,
                items: view::items(&rows, query).iter().map(project).collect(),
            };
            let wire: Vec<serde_json::Value> = rows
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "pid": r.pid,
                        "start": r.start,
                        "name": r.name,
                        "executable": r.executable,
                        "command": r.command,
                        "ports": r.ports,
                        "memory": r.memory,
                    })
                })
                .collect();
            let mut driver = Driver::open().expect("open driver");
            let got: Out = driver
                .request(serde_json::json!({
                    "event": "processes",
                    "rows": wire,
                    "query": query,
                }))
                .expect("processes driver request");
            // The command line (canary) may drive matching but
            // must never be projected into either item set.
            assert!(
                !serde_json::to_string(&got)
                    .expect("serialize got")
                    .contains(CANARY),
                "canary leaked into driver output for {query:?}"
            );
            assert_eq!(got, want, "processes parity query={query:?} rows={rows:?}");
        },
    )
    // PBT_PROFILE=nightly outranks .runs() with 1000 cases.
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
