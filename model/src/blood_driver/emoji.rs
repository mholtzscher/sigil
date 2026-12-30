//! Emoji driver parity vs the real Rust picker; no parsing or ranking reimplemented.

use super::*;
use serde::Deserialize;
use sigil_core::{CommandId, CommandRef, Effect, Outcome, Payload, Plugin, PluginId, Query};
use sigil_core::{Registry, Screen, Services, View};
use sigil_emoji::{Emoji, Settings};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("emoji");
const TONES: &str = "default light medium-light medium medium-dark dark";
const POOL: &str = "🔥 🚒 ❤️‍🔥 😂 👍 🤝 🍎 🍌 🍐 🚀 \
    🎉 🙏 🇺🇸 🏳️‍🌈 👨‍👩‍👧‍👦 #️⃣ 🐿️ ❤️ 👋 😎 \
    🚩 🍓 🐱 ⚽ 📚 🚗 💡 🌈 🦄 🎸 ⭐ \
    👍🏻 👍🏼 👍🏽 👍🏾 👍🏿 🤝🏻 🤝🏿 🫱🏻‍🫲🏿 🫱🏿‍🫲🏻 🙏🏽 👋🏾";
const BASE_COUNT: usize = 31;

#[rustfmt::skip]
const QUERIES: [&str; 40] = ["", " ", "fire", ":fire", ":fire:", ":FiRe:", "FIRE", "fire emoji",
    "flame fire", "ENGINE Fire", "heart", ":face", "face", "face emoji", ":+1:", ":thumbsup:",
    "thumbsup", "thumbs up", "handshake", ":handshake", "laugh crying lol", "hot flame lit",
    "celebrate", "please thanks", "apple", "banana", ":banana", "red apple", "rainbow flag",
    "chipmunk", "family", "xyz-nomatch", ":", "::fire::", " fire ", "emoji", "x:fire",
    "engine banana", "sun emoji", "flag"];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
struct GroupOut {
    title: String,
    count: u64,
    first: String,
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
struct EmojiOut {
    suggested: Vec<String>,
    results: Vec<String>,
    groups: Vec<GroupOut>,
    recent: Vec<String>,
    effects: Vec<String>,
}

struct Inline(PathBuf);
impl Services for Inline {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job()
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.0.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

fn grid_sections(view: &dyn View) -> Vec<(Option<String>, Vec<String>)> {
    match view.screen() {
        Screen::Grid {
            columns: 12,
            sections,
        } => sections
            .iter()
            .map(|s| {
                (
                    s.title.clone(),
                    s.items.iter().map(|i| i.key.as_str().to_string()).collect(),
                )
            })
            .collect(),
        other => panic!("expected 12-column grid, got {other:?}"),
    }
}

fn recent_keys(sections: &[(Option<String>, Vec<String>)]) -> Vec<String> {
    match sections.first() {
        Some((Some(title), keys)) if title == "Recent" => keys.clone(),
        _ => Vec::new(),
    }
}

fn groups_of(sections: &[(Option<String>, Vec<String>)]) -> Vec<GroupOut> {
    sections
        .iter()
        .filter(|(title, _)| title.as_deref() != Some("Recent"))
        .map(|(title, keys)| GroupOut {
            title: title.clone().unwrap_or_default(),
            count: keys.len() as u64,
            first: keys.first().cloned().unwrap_or_default(),
        })
        .collect()
}

fn effect_text(effects: &[Effect]) -> String {
    match effects {
        [Effect::Paste(clip)] => format!("paste:{}", clip.text.as_deref().unwrap_or_default()),
        [Effect::Copy(clip)] => format!("copy:{}", clip.text.as_deref().unwrap_or_default()),
        _ => String::new(),
    }
}

fn seed_for(pool: &[&str], kind: usize, idx: &[usize]) -> Vec<String> {
    match kind {
        0 => idx
            .iter()
            .take(6)
            .map(|&i| pool[i % pool.len()].to_string())
            .collect(),
        1 => idx
            .iter()
            .map(|&i| {
                if i % 17 == 16 {
                    "nope".into()
                } else {
                    pool[i % pool.len()].into()
                }
            })
            .collect(),
        2 => {
            let start = idx.first().copied().unwrap_or(0) % BASE_COUNT;
            let n = 20 + (idx.get(1).copied().unwrap_or(0) % 9);
            let mut v: Vec<String> = (0..n)
                .map(|k| pool[(start + k) % BASE_COUNT].into())
                .collect();
            v.push(pool[start].into());
            v.push("nope".into());
            v.push(pool[(start + 1) % BASE_COUNT].into());
            v
        }
        _ => idx
            .iter()
            .take(10)
            .map(|&i| {
                if i % 5 == 4 {
                    "nope".into()
                } else {
                    pool[i % 4].into()
                }
            })
            .collect(),
    }
}

fn payloads_for(pool: &[&str], acts: &[(usize, usize)]) -> Vec<String> {
    acts.iter()
        .map(|&(gi, verb)| {
            let g = pool[gi % pool.len()];
            match verb {
                0 => format!("paste:{g}"),
                1 => format!("copy:{g}"),
                2 => format!("bogus:{g}"),
                3 => "paste:nope".into(),
                4 => g.into(),
                _ => format!("copy:{g}:extra"),
            }
        })
        .collect()
}

fn call(
    d: &mut Driver,
    tone: &str,
    query: &str,
    recent: &[String],
    actions: &[String],
) -> EmojiOut {
    d.request(serde_json::json!({"event": "emoji", "tone": tone, "query": query, "recent": recent, "actions": actions}))
        .expect("emoji driver request")
}

#[tear_pbt::test]
fn blood_emoji_driver_matches_rust_picker() {
    let input_gen = gens::tuple((
        gens::usize_range(0..=5usize),
        gens::usize_range(0..=63usize),
        gens::usize_range(0..=3usize),
        gens::vec(gens::usize_range(0..=63usize), 0..=28usize),
        gens::vec(
            gens::tuple((
                gens::usize_range(0..=63usize),
                gens::usize_range(0..=5usize),
            )),
            0..=8usize,
        ),
    ));
    property(input_gen, |_cx, (tone_i, query_i, seed_kind, seed_idx, acts)| {
        let pool: Vec<&str> = POOL.split_whitespace().collect();
        let tone = TONES.split_whitespace().nth(tone_i % 6).expect("tone");
        let query = QUERIES[query_i % QUERIES.len()];
        let browsing = query.trim().is_empty();
        let seed = seed_for(&pool, seed_kind, &seed_idx);
        let payloads = payloads_for(&pool, &acts);

        let dir = tempfile::tempdir().expect("emoji tempdir");
        let emoji_dir = dir.path().join("emoji");
        std::fs::create_dir_all(&emoji_dir).expect("emoji data dir");
        std::fs::write(emoji_dir.join("recent.json"), serde_json::to_vec(&seed).unwrap()).expect("seed recent.json");
        let settings: Settings = serde_json::from_value(serde_json::json!({"skin_tone": tone})).expect("emoji settings");
        let emoji = Arc::new(Emoji::new(settings));
        let registry = Registry::new(vec![emoji.clone() as Arc<dyn Plugin>], Arc::new(Inline(dir.path().into())) as Arc<dyn Services>).expect("emoji registry");
        registry.start();
        let host = registry.host(ID);
        let mut view = registry.open(&CommandRef { plugin: ID, command: CommandId("pick") }).outcome.unwrap();

        view.set_query("");
        let browse = grid_sections(&*view);
        let rust_restored = recent_keys(&browse);
        let rust_groups = groups_of(&browse);
        let rust_suggested: Vec<String> = emoji.suggest(&Query::new(query)).iter().map(|i| i.key.as_str().to_string()).collect();
        assert!(rust_suggested.len() <= 8, "rust suggest cap 8 holds for {query:?}");
        view.set_query(query);
        let rust_results: Vec<String> = if browsing {
            Vec::new()
        } else {
            let sections = grid_sections(&*view);
            assert_eq!(sections[0].0.as_deref(), Some("Results"), "rust picker query is Results for {query:?}");
            sections[0].1.iter().take(16).cloned().collect()
        };

        view.set_query("");
        let mut rust_effects = Vec::new();
        for payload in &payloads {
            match view.perform(Payload(payload.clone().into()), &host) {
                Outcome::Done(effects) => rust_effects.push(effect_text(&effects)),
                Outcome::Push(_) => panic!("emoji perform must not push for {payload:?}"),
            }
        }
        view.poll();
        let rust_final = recent_keys(&grid_sections(&*view));

        let mut d = Driver::open().expect("open emoji driver");
        let browse_out = call(&mut d, tone, "", &seed, &[]);
        let main_out = call(&mut d, tone, query, &seed, &payloads);
        assert_eq!(
            browse_out,
            EmojiOut { groups: rust_groups.clone(), recent: rust_restored, ..Default::default() },
            "emoji browse groups+restored recent match Rust (tone={tone})"
        );
        assert_eq!(
            main_out,
            EmojiOut {
                suggested: rust_suggested,
                results: if browsing { Vec::new() } else { rust_results },
                groups: if browsing { rust_groups } else { Vec::new() },
                recent: rust_final,
                effects: rust_effects,
            },
            "emoji suggested/results/groups/effects/recent match Rust (tone={tone}, query={query:?})"
        );
        assert!(main_out.recent.len() <= 24, "emoji recent capped at 24 (tone={tone})");
        let mut seen = HashSet::new();
        assert!(main_out.recent.iter().all(|k| seen.insert(k.clone())), "emoji recent has no duplicates (tone={tone})");
    })
    .runs(40)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
