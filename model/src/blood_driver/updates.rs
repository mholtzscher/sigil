//! D10 update selection: generated feeds (known precedence
//! order by construction, JSON text templates) go to the real
//! Blood driver (`select_update` event, production
//! update_feed selection). The expected offer is computed
//! from the generated indices and mutation kind alone — no
//! parser is reimplemented here.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

// Ascending semver precedence; +build entries share the
// precedence of the release before them.
const CHAIN: [&str; 14] = [
    "0.9.0",
    "1.0.0-alpha",
    "1.0.0-alpha.1",
    "1.0.0-alpha.beta",
    "1.0.0-beta",
    "1.0.0-beta.2",
    "1.0.0-beta.11",
    "1.0.0-rc.1",
    "1.0.0",
    "1.0.0+build",
    "1.0.1",
    "1.2.0",
    "2.0.0",
    "2.0.0+build.5",
];
const SIZES: [u64; 3] = [1, 123456, 268435456];
const SEL_URL: &str =
    "https://github.com/mholtzscher/sigil/releases/download/dev/sigil-macos-arm64.tar.gz";
const OTHER_URL: &str =
    "https://github.com/mholtzscher/sigil/releases/download/dev/sigil-linux-x64.tar.gz";
const NOTES_URL: &str = "https://github.com/mholtzscher/sigil/releases/tag/v1";

fn rank(index: u64) -> u64 {
    index - u64::from(index >= 9) - u64::from(index >= 13)
}

fn signature() -> String {
    format!("{}==", "A".repeat(86))
}

fn feed_text(
    version: &str,
    channel: &str,
    target_present: bool,
    mutation: u64,
    size: u64,
) -> String {
    let sha_ok = "a".repeat(64);
    let (sel_sha, sel_size, sel_url, other_size) = match mutation {
        1 => ("A".repeat(64), size, SEL_URL.to_string(), size),
        2 => (sha_ok.clone(), 0, SEL_URL.to_string(), size),
        3 => (sha_ok.clone(), 268435457, SEL_URL.to_string(), size),
        4 => (sha_ok.clone(), size, SEL_URL.to_string(), 0),
        5 => (
            sha_ok.clone(),
            size,
            "https://github.com/mholtzscher/sigil/releases/download/%2e%2e/evil.tar.gz".to_string(),
            size,
        ),
        6 => (
            sha_ok.clone(),
            size,
            "https://evil.example/sigil.tar.gz".to_string(),
            size,
        ),
        _ => (sha_ok.clone(), size, SEL_URL.to_string(), size),
    };
    let schema = if mutation == 9 { 2 } else { 1 };
    let feed_channel = if mutation == 8 {
        if channel == "stable" { "dev" } else { "stable" }
    } else {
        channel
    };
    let mut selected = serde_json::json!({
        "url": sel_url, "size": sel_size, "sha256": sel_sha, "signature": signature(),
    });
    if mutation == 7 {
        selected
            .as_object_mut()
            .expect("target object")
            .insert("extra".into(), serde_json::json!(1));
    }
    let other = serde_json::json!({
        "url": OTHER_URL, "size": other_size, "sha256": sha_ok, "signature": signature(),
    });
    let mut targets = serde_json::Map::new();
    if target_present {
        targets.insert("macos-arm64".into(), selected);
    }
    targets.insert("linux-x64".into(), other);
    let mut text = serde_json::json!({
        "schema": schema,
        "app": "sigil",
        "channel": feed_channel,
        "release": {
            "version": version,
            "published_at": "2026-01-02T03:04:05Z",
            "notes_url": NOTES_URL,
            "targets": targets,
        },
    })
    .to_string();
    if mutation == 11 && target_present {
        // Escaped duplicate of the selected target's size key:
        // "s\u0069ze" decodes to "size", so strict parsers see
        // the field twice. String surgery on the serialized
        // feed (serde_json::Map cannot hold the duplicate).
        let mac = text.find("\"macos-arm64\"").expect("macos target");
        let size_at = text[mac..].find("\"size\":").expect("size field") + mac;
        let num_start = size_at + "\"size\":".len();
        let comma = text[num_start..].find(',').expect("size comma") + num_start;
        let num = text[num_start..comma].to_string();
        text.insert_str(comma, &format!(",\"s\\u0069ze\":{num}"));
    }
    text
}

#[derive(Deserialize)]
struct Out {
    offer: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    notes_url: String,
}

#[tear_pbt::test]
fn blood_select_update_matches_construction() {
    property(
        (
            gens::u64_range(0..=13u64),
            gens::u64_range(0..=13u64),
            gens::u64_range(0..=1u64),
            gens::u64_range(0..=11u64),
            gens::bool(),
            gens::u64_range(0..=2u64),
        ),
        |cx, (running_idx, feed_idx, channel_idx, mutation, target_present, size_idx)| {
            cx.collect(if mutation == 0 {
                "valid-feed"
            } else {
                "mutated-feed"
            });
            cx.collect(if rank(feed_idx) == rank(running_idx) {
                "equal-precedence"
            } else {
                "unequal-precedence"
            });
            let channel = if channel_idx == 0 { "stable" } else { "dev" };
            let size = SIZES[size_idx as usize];
            let running = if mutation == 10 {
                "1.0"
            } else {
                CHAIN[running_idx as usize]
            };
            let feed = feed_text(
                CHAIN[feed_idx as usize],
                channel,
                target_present,
                mutation,
                size,
            );
            // Mutations 1,2,3,5,6,7 corrupt only the selected
            // (macos) target, so they invalidate the feed only
            // when that target is present; 4 (linux), 8 (channel),
            // 9 (schema), 10 (running) always invalidate.
            let selected_invalid = matches!(mutation, 1 | 2 | 3 | 5 | 6 | 7 | 11) && target_present;
            let always_invalid = matches!(mutation, 4 | 8 | 9 | 10);
            let (want_offer, want_version) = if selected_invalid || always_invalid {
                ("invalid", "")
            } else if rank(feed_idx) > rank(running_idx) && target_present {
                ("newer", CHAIN[feed_idx as usize])
            } else {
                ("up-to-date", "")
            };
            let req = serde_json::json!({
                "event": "select_update",
                "channel": channel,
                "running": running,
                "target": "macos-arm64",
                "feed": feed,
            });
            let mut d = Driver::open().expect("open driver");
            let out: Out = d.request(req).expect("select_update request");
            assert_eq!(out.offer, want_offer, "offer-matches-construction");
            if want_offer == "newer" {
                assert_eq!(out.version, want_version, "newer-version-echoed");
                assert_eq!(out.url, SEL_URL, "newer-url-is-selected-target");
                assert_eq!(out.size, size, "newer-size-is-selected-target");
                assert_eq!(out.sha256, "a".repeat(64), "newer-sha-is-selected-target");
                assert_eq!(out.notes_url, NOTES_URL, "newer-notes-url");
            }
        },
    )
    .example((8, 9, 0, 0, true, 1))
    .example((9, 8, 0, 0, true, 1))
    .example((7, 8, 1, 0, true, 0))
    .example((8, 13, 0, 0, false, 1))
    .example((0, 5, 0, 4, true, 1))
    .example((0, 5, 0, 7, true, 1))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
