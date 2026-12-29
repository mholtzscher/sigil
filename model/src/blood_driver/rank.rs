//! A2 rank differential: generated catalogs, suggestions, queries, limits
//! and v2 frecency histories go to the real Blood driver (`rank` event)
//! and to the Rust oracle (Registry + search_job over a Frecency::load
//! snapshot of the same JSON). Hits and the post-refresh selection must
//! agree exactly.

use super::*;
use serde::Deserialize;
use sigil_core::{
    Action, Effect, Frecency, Item, Manifest, Plugin, PluginId, Query, Registry, Services,
};
use std::{fs, path::PathBuf, sync::Arc};
use tear_pbt::prelude::*;

const NOW: u64 = 1_800_000_000;
const PLUGINS: [&str; 2] = ["a", "b"];
const KEYS: [&str; 5] = ["x", "term", "notes", "café", "n"];
const TITLES: [&str; 8] = [
    "Term",
    "Terminal",
    "Notes",
    "café",
    "Calc",
    "A Term",
    "αβγ",
    "Term Notes",
];
const KWS: [&str; 5] = ["term", "calc", "note", "café", "z"];
const QUERIES: [&str; 14] = [
    "",
    "  ",
    "term",
    "notes term",
    "term notes",
    "café",
    "CAFÉ",
    "αβγ",
    "etrminal",
    "terminl",
    "cfaé",
    "calc",
    "n",
    "x",
];
const AFFQ: [&str; 7] = ["term", "ter", "notes", "café", "αβγ", "term notes", "n"];
const SCORES: [f64; 9] = [0.0, 0.25, 1.849, 1.85, 1.851, 3.0, 8.0, 64.0, 1000.0];
const AGES: [i64; 6] = [-2_592_000, -864_000, -86_400, -3_600, 0, 3_600];

type Row = (
    &'static str,
    &'static str,
    &'static str,
    Vec<&'static str>,
    bool,
);
type UsageRow = (&'static str, &'static str, f64, i64);
type AffRow = (&'static str, &'static str, &'static str, f64, i64);

#[derive(Deserialize)]
struct HitOut {
    id: String,
    title: String,
    stratum: String,
    score: i64,
}

#[derive(Deserialize)]
struct Out {
    hits: Vec<HitOut>,
    selected: Option<String>,
}

struct Source(PluginId, Vec<Item>);
impl Plugin for Source {
    fn manifest(&self) -> Manifest {
        Manifest::new(self.0.0, "Test")
    }
    fn suggest(&self, _: &Query) -> Vec<Item> {
        self.1.clone()
    }
}

struct NoServices;
impl Services for NoServices {
    fn wake(&self) {}
    fn spawn(&self, _: Box<dyn FnOnce() + Send>) {
        unreachable!()
    }
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

fn make_item(r: &Row) -> Item {
    let mut item = Item::new(r.1, r.2, Action::new("Open", Effect::Hud(String::new())));
    for kw in &r.3 {
        item = item.keyword(*kw);
    }
    if r.4 {
        item = item.sensitive("Private");
    }
    item
}

fn row_json(r: &Row) -> serde_json::Value {
    serde_json::json!({
        "plugin": r.0, "key": r.1, "title": r.2, "keywords": r.3, "sensitive": r.4,
    })
}

fn history_json(usage: &[UsageRow], affinity: &[AffRow]) -> String {
    let mut usage_map = serde_json::Map::new();
    for (p, k, score, delta) in usage {
        usage_map.insert(
            format!("{p}/{k}"),
            serde_json::json!({
                "score": score,
                "at_unix_secs": (NOW as i64 + delta) as u64,
            }),
        );
    }
    let mut affinity_map = serde_json::Map::new();
    for (q, p, k, score, delta) in affinity {
        let inner = affinity_map
            .entry(*q)
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .expect("affinity object");
        inner.insert(
            format!("{p}/{k}"),
            serde_json::json!({
                "score": score,
                "at_unix_secs": (NOW as i64 + delta) as u64,
            }),
        );
    }
    serde_json::json!({
        "version": 2, "usage": usage_map, "affinity": affinity_map,
    })
    .to_string()
}

#[tear_pbt::test]
fn blood_rank_matches_rust_search() {
    let item = || {
        gens::tuple((
            gens::constant_from(PLUGINS),
            gens::constant_from(KEYS),
            gens::constant_from(TITLES),
            gens::vec(gens::constant_from(KWS), 0..=2usize),
            gens::bool(),
        ))
    };
    let usage = || {
        gens::tuple((
            gens::constant_from(PLUGINS),
            gens::constant_from(KEYS),
            gens::constant_from(SCORES),
            gens::constant_from(AGES),
        ))
    };
    let affinity = || {
        gens::tuple((
            gens::constant_from(AFFQ),
            gens::constant_from(PLUGINS),
            gens::constant_from(KEYS),
            gens::constant_from(SCORES),
            gens::constant_from(AGES),
        ))
    };
    property(
        (
            gens::vec(item(), 0..=5usize),
            gens::vec(item(), 0..=3usize),
            gens::constant_from(QUERIES),
            gens::u64_range(0..=6u64),
            gens::u64_range(0..=6u64),
            gens::vec(usage(), 0..=4usize),
            gens::vec(affinity(), 0..=4usize),
        ),
        |cx, (catalog, suggestions, query, limit, down, usage_rows, aff_rows)| {
            cx.collect(if query.trim().is_empty() {
                "empty-query"
            } else {
                "nonempty-query"
            });
            cx.collect(if limit == 0 {
                "zero-limit"
            } else {
                "positive-limit"
            });
            let hist = history_json(&usage_rows, &aff_rows);

            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("frecency.json");
            fs::write(&path, &hist).expect("write history");
            let snapshot = Frecency::load(&path).snapshot(NOW);

            let plugins: Vec<Arc<dyn Plugin>> = PLUGINS
                .iter()
                .map(|name| {
                    let rows: Vec<Item> = suggestions
                        .iter()
                        .filter(|r| r.0 == *name)
                        .map(make_item)
                        .collect();
                    Arc::new(Source(PluginId(name), rows)) as Arc<dyn Plugin>
                })
                .collect();
            let registry = Registry::new(plugins, Arc::new(NoServices)).expect("registry");
            registry.start();
            for name in PLUGINS {
                let rows: Vec<Item> = catalog
                    .iter()
                    .filter(|r| r.0 == name)
                    .map(make_item)
                    .collect();
                registry.host(PluginId(name)).publish(rows);
            }
            let want: Vec<(String, String, String, i64)> =
                registry.search_job(Query::new(query), snapshot, limit as usize)()
                    .iter()
                    .map(|h| {
                        (
                            format!("{}/{}", h.item.plugin, h.item.key.as_str()),
                            h.data.title.clone(),
                            format!("{:?}", h.stratum),
                            h.score,
                        )
                    })
                    .collect();
            let want_selected = if want.is_empty() {
                None
            } else {
                let at = std::cmp::min(down as usize, want.len() - 1);
                Some(want[at].0.clone())
            };

            let req = serde_json::json!({
                "event": "rank",
                "query": query,
                "limit": limit,
                "now": NOW,
                "original": hist,
                "catalog": catalog.iter().map(row_json).collect::<Vec<_>>(),
                "suggestions": suggestions.iter().map(row_json).collect::<Vec<_>>(),
                "down": down,
            });
            let mut d = Driver::open().expect("open driver");
            let out: Out = d.request(req).expect("rank request");
            let got: Vec<(String, String, String, i64)> = out
                .hits
                .iter()
                .map(|h| (h.id.clone(), h.title.clone(), h.stratum.clone(), h.score))
                .collect();
            assert_eq!(got, want, "rank-hits-match-rust-oracle");
            assert_eq!(
                out.selected, want_selected,
                "selected-by-identity-after-refresh"
            );
        },
    )
    .example((
        vec![
            ("a", "x", "Term", vec![], false),
            ("b", "x", "Term", vec![], true),
        ],
        vec![],
        "term",
        6,
        0,
        vec![],
        vec![("term", "a", "x", 1.849, 0)],
    ))
    .example((
        vec![
            ("a", "x", "Term", vec![], false),
            ("b", "x", "Term", vec![], true),
        ],
        vec![],
        "term",
        6,
        0,
        vec![],
        vec![("term", "a", "x", 1.85, 0)],
    ))
    .example((
        vec![
            ("a", "x", "Term", vec![], false),
            ("b", "x", "Term", vec![], true),
        ],
        vec![],
        "term",
        6,
        0,
        vec![],
        vec![("term", "a", "x", 1.851, 0)],
    ))
    .example((
        vec![("a", "x", "CatalogTitle", vec![], false)],
        vec![("a", "x", "SuggestTitle", vec![], false)],
        "term",
        6,
        0,
        vec![],
        vec![],
    ))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
