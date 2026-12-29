//! Deterministic ranking eval over a synthetic catalog (120 apps, 17 built-ins,
//! 10 quicklinks, 10 scripts). Rank cases feed Hit@1/Hit@3/MRR; boolean contract
//! checks are reported separately as gates and never counted as ranks. Cold
//! cases (empty history) are measured, not required; warm cases assert the
//! rank the design contract requires. Case tables are pipe-delimited rows
//! with >-separated fields.
use sigil_core::*;
use std::collections::HashMap;
use std::time::Instant;
mod support;

const APPS: PluginId = PluginId("apps");
const SIGIL: PluginId = PluginId("sigil");
const QUICKLINKS: PluginId = PluginId("quicklinks");
const SCRIPTS: PluginId = PluginId("scripts");
const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

const APP_TITLES: &str = concat!(
    "1Password|Adobe Acrobat|Affinity Designer|Affinity Photo|Airtable|Alfred|Android Studio|Anytype|Arc|Audacity|",
    "AppCleaner|Asana|Authy|Backblaze|Bartender|Bear|Beeper|BetterDisplay|BetterZip|Bitwarden|",
    "Blender|Brave|Calculator|Calendar|Calibre|Canva|ChatGPT|CleanMyMac|ClickUp|Clock|Cursor|Dash|Discord|Docker|",
    "Dropbox|DuckDuckGo|Eagle|Evernote|Figma|Finder|Firefox|Fork|ForkLift|Ghostty|GitHub Desktop|Google Chrome|",
    "Google Drive|Grammarly|HandBrake|Hazel|Home Assistant|iMovie|ImageOptim|Inkscape|Insomnia|IntelliJ IDEA|iTerm2|",
    "IINA|Keynote|Linear|Logitech G Hub|Mail|Maps|Marked 2|Messenger|Microsoft Excel|Microsoft Outlook|",
    "Microsoft Teams|Microsoft Word|Miro|Music|Notion|Notes|Numbers|Obsidian|OneDrive|OpenCode|Opera|Pages|",
    "Parallels Desktop|Photos|Plex|Postman|Proton Mail|AppCode|PyCharm|QuickTime Player|Raindrop.io|Raycast|",
    "Rectangle|Reeder|Reminders|Rider|Safari|Path Finder|Shortcuts|Signal|Slack|Spark Mail|Spotify|Steam|",
    "Sublime Text|System Settings|TablePlus|Telegram|Terminal|TextEdit|Things|Thunderbird|Todoist|Tower|VLC|",
    "Visual Studio Code|Warp|WhatsApp|Xcode|Zed|Zoom|WebStorm|OrbStack",
);
const BUILTIN_TITLES: &str = "About Sigil|Appearance|Check for Updates|Clipboard History|Emoji Picker|Hotkeys|Keyboard Shortcuts|Launch at Login|Login Items|Quit Sigil|Restart Sigil|Send Feedback|Settings|Preferences|Toggle Streamer Mode|Update Sigil|Version Info";
const QUICKLINK_TITLES: &str = "Amazon Search|Apple Maps Directions|DuckDuckGo Search|GitHub Search|Google Search|Google Translate|MDN Search|Stack Overflow Search|Wikipedia Search|YouTube Search";
const SCRIPT_TITLES: &str = "Build Project|Clean Downloads|Deploy Staging|Lint and Test|Restart Containers|Rotate Logs|Run Tests|Sync Repos|Toggle Dark Mode|Warm Caches";

fn slug(title: &str) -> String {
    let mut out = String::new();
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// Aliases that make distractors genuinely match the queries they compete on.
fn keywords(title: &str) -> &'static [&'static str] {
    match title {
        "AppCode" => &["xcode"],
        "Arc" => &["safari"],
        "ForkLift" => &["finder"],
        "GitHub Desktop" => &["gh"],
        "GitHub Search" => &["gh sigil", "gh pr fix"],
        "Google Chrome" => &["browser"],
        "Google Search" => &["g rust"],
        "iTerm2" => &["terminal"],
        "Microsoft Outlook" => &["calendar", "mail"],
        "Notion" => &["notes"],
        "OrbStack" => &["docker"],
        "Safari" => &["browser"],
        _ => &[],
    }
}

fn item(title: &str) -> Item {
    keywords(title).iter().fold(
        Item::new(slug(title), title, Action::new("Open", Effect::Close)),
        |item, keyword| item.keyword(*keyword),
    )
}

/// Split a case table into rows, then fields.
fn rows(table: &'static str) -> Vec<Vec<&'static str>> {
    table
        .split('|')
        .map(|row| row.split('>').collect())
        .collect()
}

fn fields<'b, const N: usize>(row: &[&'b str]) -> [&'b str; N] {
    row.try_into().unwrap_or_else(|_| panic!("row field count"))
}

struct Fixture {
    snap: CatalogSnapshot,
    by_title: HashMap<String, ItemRef>,
}

fn fixture() -> Fixture {
    let catalogs = Catalogs::default();
    let mut by_title = HashMap::new();
    for (plugin, titles) in [
        (APPS, APP_TITLES),
        (SIGIL, BUILTIN_TITLES),
        (QUICKLINKS, QUICKLINK_TITLES),
        (SCRIPTS, SCRIPT_TITLES),
    ] {
        let items = titles
            .split('|')
            .map(|title| {
                by_title.insert(
                    title.to_owned(),
                    ItemRef {
                        plugin,
                        key: slug(title).into(),
                    },
                );
                item(title)
            })
            .collect();
        catalogs.publish(plugin, items);
    }
    assert_eq!(by_title.len(), 157, "catalog size 120+17+10+10");
    Fixture {
        snap: catalogs.snapshot(),
        by_title,
    }
}

impl Fixture {
    fn reference(&self, title: &str) -> ItemRef {
        self.by_title
            .get(title)
            .unwrap_or_else(|| panic!("in catalog: {title}"))
            .clone()
    }
    fn hits(&self, query: &str, frecency: &FrecencySnapshot) -> Vec<Hit> {
        search(&self.snap, vec![], &Query::new(query), frecency, 100)
    }
}

fn frecency() -> (tempfile::TempDir, Frecency) {
    let dir = support::tempdir().expect("tempdir");
    let history = Frecency::load(dir.path().join("frecency.json"));
    (dir, history)
}

fn record(frecency: &mut Frecency, item: &ItemRef, query: Option<&str>, times: usize, at: u64) {
    let query = query.map(Query::new);
    for _ in 0..times {
        frecency.record(item, query.as_ref(), at);
    }
}

fn rank_of(hits: &[Hit], expected: &ItemRef) -> Option<usize> {
    hits.iter()
        .position(|hit| hit.item == *expected)
        .map(|index| index + 1)
}

#[derive(Default)]
struct Bucket {
    name: &'static str,
    ranks: Vec<Option<usize>>,
    cold_misses: Vec<String>,
    required_failures: Vec<String>,
}

impl Bucket {
    /// Record one rank case. required is the contract rank for warm cases;
    /// None marks a cold/measured case that only feeds the metrics.
    fn score(&mut self, label: &str, hits: &[Hit], expected: &ItemRef, required: Option<usize>) {
        let rank = rank_of(hits, expected);
        self.ranks.push(rank);
        match required {
            Some(want) if rank != Some(want) => self.required_failures.push(format!(
                "{}: {} want rank {}, hits {:?}",
                self.name,
                label,
                want,
                hits.iter()
                    .map(|hit| hit.data.title.as_str())
                    .take(5)
                    .collect::<Vec<_>>()
            )),
            Some(_) => {}
            None if rank != Some(1) => self.cold_misses.push(format!("{}: rank {:?}", label, rank)),
            None => {}
        }
    }

    fn rank_case(
        &mut self,
        fixture: &Fixture,
        snapshot: &FrecencySnapshot,
        stage: &str,
        query: &str,
        target: &str,
        required: Option<usize>,
    ) {
        let hits = fixture.hits(query, snapshot);
        let label = format!("{stage} {query}->{target}");
        self.score(&label, &hits, &fixture.reference(target), required);
    }

    fn metrics(&self) -> (f64, f64, f64) {
        let n = self.ranks.len().max(1) as f64;
        (
            self.ranks.iter().filter(|rank| **rank == Some(1)).count() as f64 / n,
            self.ranks
                .iter()
                .filter(|rank| rank.is_some_and(|rank| rank <= 3))
                .count() as f64
                / n,
            self.ranks
                .iter()
                .map(|rank| rank.map_or(0.0, |rank| 1.0 / rank as f64))
                .sum::<f64>()
                / n,
        )
    }
}

fn gate(
    gates: &mut Vec<(&'static str, bool, String)>,
    name: &'static str,
    passed: bool,
    detail: String,
) {
    gates.push((name, passed, detail));
}

#[test]
fn search_ranking_eval() {
    let fixture = fixture();
    let empty = FrecencySnapshot::new();
    let mut buckets: Vec<Bucket> = Vec::new();
    let mut gates: Vec<(&'static str, bool, String)> = Vec::new();
    let reference = |title: &str| fixture.reference(title);

    // 1. Heavy usage: a 200-launch distractor that really matches via keyword
    // must not overpower the exact textual target.
    {
        let mut bucket = Bucket {
            name: "heavy-usage-distraction",
            ..Bucket::default()
        };
        let cases = rows(
            "safari>Safari>Arc|terminal>Terminal>iTerm2|notes>Notes>Notion|calendar>Calendar>Microsoft Outlook|finder>Finder>ForkLift|docker>Docker>OrbStack|xcode>Xcode>AppCode",
        );
        let (_dir, mut frecency) = frecency();
        for case in &cases {
            let [_, _, distractor] = fields(case);
            record(&mut frecency, &reference(distractor), None, 200, NOW);
        }
        let heavy = frecency.snapshot(NOW);
        for (stage, snapshot, required) in [("cold", &empty, None), ("heavy", &heavy, Some(1))] {
            for case in &cases {
                let [query, target, _] = fields(case);
                bucket.rank_case(&fixture, snapshot, stage, query, target, required);
            }
        }
        buckets.push(bucket);
    }

    // 2. Query disambiguation: cold ranks measured; after two picks per query
    // each query must latch to its own target simultaneously.
    {
        let mut bucket = Bucket {
            name: "query-disambiguation",
            ..Bucket::default()
        };
        let pairs = rows("sl>Slack|sa>Safari|ca>Calculator|cal>Calendar|te>Terminal|no>Notes");
        let (_dir, mut frecency) = frecency();
        for pair in &pairs {
            let [query, target] = fields(pair);
            record(&mut frecency, &reference(target), Some(query), 2, NOW);
        }
        let learned = frecency.snapshot(NOW);
        for (stage, snapshot, required) in [("cold", &empty, None), ("learned", &learned, Some(1))]
        {
            for pair in &pairs {
                let [query, target] = fields(pair);
                bucket.rank_case(&fixture, snapshot, stage, query, target, required);
            }
        }
        buckets.push(bucket);
    }

    // 3. Habit switching: one misclick absorbed, second intentional pick flips.
    {
        let mut bucket = Bucket {
            name: "habit-switching",
            ..Bucket::default()
        };
        for row in rows("cal>Calendar>Calculator|te>Terminal>TextEdit") {
            let [query, old, new] = fields(&row);
            let (_dir, mut frecency) = frecency();
            bucket.rank_case(&fixture, &empty, "cold", query, old, None);
            record(&mut frecency, &reference(old), Some(query), 50, NOW);
            let snapshot = frecency.snapshot(NOW);
            bucket.rank_case(&fixture, &snapshot, "habit", query, old, Some(1));
            record(&mut frecency, &reference(new), Some(query), 1, NOW);
            let snapshot = frecency.snapshot(NOW);
            bucket.rank_case(&fixture, &snapshot, "misclick", query, old, Some(1));
            record(&mut frecency, &reference(new), Some(query), 1, NOW);
            let snapshot = frecency.snapshot(NOW);
            bucket.rank_case(&fixture, &snapshot, "flip", query, new, Some(1));
        }
        let (_dir, mut frecency) = frecency();
        record(
            &mut frecency,
            &reference("Finder"),
            None,
            100,
            NOW - 90 * DAY,
        );
        record(&mut frecency, &reference("Finder"), None, 1, NOW);
        record(&mut frecency, &reference("Docker"), None, 8, NOW);
        bucket.rank_case(&fixture, &empty, "cold", "", "Docker", None);
        let snapshot = frecency.snapshot(NOW);
        bucket.rank_case(&fixture, &snapshot, "fresh", "", "Docker", Some(1));
        let hits = fixture.hits("", &snapshot);
        let docker = rank_of(&hits, &reference("Docker"));
        let finder = rank_of(&hits, &reference("Finder"));
        gate(
            &mut gates,
            "stale Finder below fresh Docker",
            finder.is_none_or(|finder| docker.is_some_and(|docker| finder > docker)),
            format!("docker={docker:?} finder={finder:?}"),
        );
        buckets.push(bucket);
    }

    // 4. Explicit plugin syntax: suggestions rank first cold and under heavy
    // catalog usage; catalog distractors match via keyword (see keywords()).
    {
        let mut bucket = Bucket {
            name: "explicit-plugin-syntax",
            ..Bucket::default()
        };
        let cases = rows(concat!(
            "quicklinks>g rust>crates-search>Search Rust Crates>1|",
            "github>gh sigil>repo-sigil>mholtzscher/sigil>1|",
            "github>gh pr fix>pr-fix>Fix PR in sigil>1|",
            "aws>aws prod>prod-console>AWS Prod Console>0|",
            "gif>gif cat>cat-gifs>Cat GIFs>0|",
            "emoji>:fire>fire>Fire Emoji>0",
        ));
        let (_dir, mut frecency) = frecency();
        for title in [
            "GitHub Desktop",
            "Google Chrome",
            "GitHub Search",
            "Google Search",
        ] {
            record(&mut frecency, &reference(title), None, 200, NOW);
        }
        let heavy = frecency.snapshot(NOW);
        for (stage, snapshot, warm_only) in [("cold", &empty, false), ("heavy", &heavy, true)] {
            for case in &cases {
                let [plugin, query, key, title, heavy_case] = fields(case);
                if warm_only && heavy_case != "1" {
                    continue;
                }
                let plugin = PluginId(plugin);
                let suggestion = Item::new(key, title, Action::new("Open", Effect::Close));
                let hits = search(
                    &fixture.snap,
                    vec![(plugin, vec![suggestion])],
                    &Query::new(query),
                    snapshot,
                    100,
                );
                let label = format!("{stage} suggested {query}");
                bucket.score(
                    &label,
                    &hits,
                    &ItemRef {
                        plugin,
                        key: key.into(),
                    },
                    Some(1),
                );
            }
        }
        buckets.push(bucket);
    }

    // 5. Typo recovery (cold by nature), plus gating contract checks as gates.
    {
        let mut bucket = Bucket {
            name: "typo-recovery",
            ..Bucket::default()
        };
        for row in rows(
            "opnecode>OpenCode|termianl>Terminal|calcuator>Calculator|safary>Safari|calender>Calendar|sptoify>Spotify|fider>Finder|gostty>Ghostty",
        ) {
            let [query, target] = fields(&row);
            bucket.rank_case(&fixture, &empty, "typo", query, target, Some(1));
        }
        let hits = fixture.hits("calendar", &empty);
        let calendar_first = hits.first().is_some_and(|hit| hit.data.title == "Calendar");
        let no_typo = hits.iter().all(|hit| hit.stratum != Stratum::Typo);
        gate(
            &mut gates,
            "real match suppresses OSA-1",
            calendar_first && no_typo,
            format!(
                "hits={:?}",
                hits.iter()
                    .map(|hit| (hit.data.title.clone(), hit.stratum))
                    .collect::<Vec<_>>()
            ),
        );
        let hits = fixture.hits("zde", &empty);
        gate(
            &mut gates,
            "OSA-1 gated below 4 chars",
            hits.iter().all(|hit| hit.data.title != "Zed"),
            format!("zde hits={}", hits.len()),
        );
        let hits = fixture.hits("zzzzzz", &empty);
        gate(
            &mut gates,
            "nonsense query empty",
            hits.is_empty(),
            format!("zzzzzz hits={}", hits.len()),
        );
        buckets.push(bucket);
    }

    // 6. First-launch empty query: cold ranks measured; after three launches
    // the late-alphabet apps must occupy rows 1-3 in order.
    {
        let mut bucket = Bucket {
            name: "first-launch-empty-query",
            ..Bucket::default()
        };
        let hits = fixture.hits("", &empty);
        for title in ["1Password", "Calculator", "Zed"] {
            bucket.rank_case(&fixture, &empty, "cold", "", title, None);
        }
        let sorted = hits
            .windows(2)
            .all(|pair| pair[0].data.title <= pair[1].data.title);
        let has_calculator = hits.iter().any(|hit| hit.data.title == "Calculator");
        let has_about = hits.iter().any(|hit| hit.data.title == "About Sigil");
        gate(
            &mut gates,
            "fresh empty fills limit A-Z",
            hits.len() == 100 && sorted,
            format!("len={} sorted={sorted}", hits.len()),
        );
        gate(
            &mut gates,
            "fresh empty surfaces apps+builtins",
            has_calculator && has_about,
            format!("calculator={has_calculator} about={has_about}"),
        );
        let (_dir, mut frecency) = frecency();
        for title in ["Warp", "Zed", "Zoom"] {
            record(&mut frecency, &reference(title), None, 1, NOW);
        }
        let snapshot = frecency.snapshot(NOW);
        for (title, want) in [("Warp", 1), ("Zed", 2), ("Zoom", 3)] {
            bucket.rank_case(&fixture, &snapshot, "launched", "", title, Some(want));
        }
        buckets.push(bucket);
    }

    let all_ranks: Vec<Option<usize>> = buckets
        .iter()
        .flat_map(|bucket| bucket.ranks.iter().copied())
        .collect();
    for bucket in &buckets {
        let (hit1, hit3, mrr) = bucket.metrics();
        println!(
            "rank {}: n={} hit@1={hit1:.3} hit@3={hit3:.3} mrr={mrr:.3}",
            bucket.name,
            bucket.ranks.len()
        );
        for miss in &bucket.cold_misses {
            println!("  cold-miss {}: {}", bucket.name, miss);
        }
    }
    let overall = Bucket {
        ranks: all_ranks,
        ..Bucket::default()
    };
    let (hit1, hit3, mrr) = overall.metrics();
    println!(
        "rank overall: n={} hit@1={hit1:.3} hit@3={hit3:.3} mrr={mrr:.3}",
        overall.ranks.len()
    );
    let gates_passed = gates.iter().filter(|gate| gate.1).count();
    println!("gates: {gates_passed}/{} passed", gates.len());
    for (name, passed, detail) in &gates {
        if !passed {
            println!("gate FAIL {name}: {detail}");
        }
    }
    let required_failures: Vec<&String> = buckets
        .iter()
        .flat_map(|bucket| bucket.required_failures.iter())
        .collect();
    for failure in &required_failures {
        println!("required FAIL {failure}");
    }
    assert!(
        (40..=60).contains(&overall.ranks.len()),
        "rank scenario count {}",
        overall.ranks.len()
    );

    assert!(
        required_failures.is_empty() && gates.iter().all(|gate| gate.1),
        "required/gate failures"
    );
}

fn percentile(sorted: &[u64], pct: usize) -> u64 {
    sorted[(sorted.len() * pct / 100).min(sorted.len() - 1)]
}

fn time_query(
    label: &str,
    snapshot: &CatalogSnapshot,
    query: &Query,
    frecency: &FrecencySnapshot,
) -> (u64, u64) {
    const WARMUP: usize = 50;
    const RUNS: usize = 500;
    for _ in 0..WARMUP {
        std::hint::black_box(search(snapshot, vec![], query, frecency, 100));
    }
    let mut durations = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let started = Instant::now();
        let hits = search(snapshot, vec![], query, frecency, 100);
        durations.push(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX));
        std::hint::black_box(&hits);
    }
    durations.sort_unstable();
    let (p50, p99) = (percentile(&durations, 50), percentile(&durations, 99));
    println!("{label} | {RUNS} | {WARMUP} | {p50} | {p99}");
    (p50, p99)
}

#[test]
#[ignore = "release latency check: cargo test --release -p sigil-core --test search_eval -- --ignored --nocapture"]
fn search_latency_worst_case() {
    let catalogs = Catalogs::default();
    let items = (0..200)
        .map(|index| {
            Item::new(
                format!("app-{index}"),
                format!("Slack-like App {index:03}"),
                Action::new("Open", Effect::Close),
            )
        })
        .collect();
    catalogs.publish(APPS, items);
    let snapshot = catalogs.snapshot();

    let dir = support::tempdir().expect("tempdir");
    let path = dir.path().join("frecency.json");
    let mut frecency = Frecency::load(&path);
    let usage_item = |index: usize| ItemRef {
        plugin: APPS,
        key: format!("app-{index}").into(),
    };
    for index in 0..1_024 {
        record(&mut frecency, &usage_item(index), None, 1, NOW);
    }
    // 2,048 distinct (query, item) pairs over the same 1,024 items, so the
    // saved usage table stays at exactly 1,024 entries.
    for index in 0..2_048 {
        let query = match index % 4 {
            0 => format!("sl{index}"),
            1 => format!("saf{index}"),
            2 => format!("zzzz{index}"),
            _ => format!("q{index}xyz"),
        };
        record(
            &mut frecency,
            &usage_item(index % 1_024),
            Some(&query),
            1,
            NOW,
        );
    }
    frecency
        .pending_save()
        .expect("pending save")
        .write()
        .expect("saved frecency");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("saved json"))
            .expect("saved json");
    let affinity_entries: usize = saved["affinity"]
        .as_object()
        .expect("affinity object")
        .values()
        .map(|inner| inner.as_object().expect("affinity inner object").len())
        .sum();
    assert_eq!(
        saved["usage"].as_object().expect("usage object").len(),
        1_024,
        "saved usage entries"
    );
    assert_eq!(affinity_entries, 2_048, "saved affinity entries");
    let frecency = frecency.snapshot(NOW);
    assert_eq!(frecency.usage_len(), 1_024, "snapshot usage entries");

    println!("workload | runs | warmup | p50_us | p99_us");
    for (label, raw) in [("empty", ""), ("sl", "sl"), ("zzzzzz", "zzzzzz")] {
        let (_, p99) = time_query(label, &snapshot, &Query::new(raw), &frecency);
        assert!(p99 < 2_000, "{label} p99 {p99}us must be < 2000us");
    }
}
