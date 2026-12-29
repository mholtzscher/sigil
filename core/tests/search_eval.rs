//! Deterministic ranking eval over a synthetic catalog (120 apps, 17 built-ins,
//! 10 quicklinks, 10 scripts). Rank cases feed Hit@1/Hit@3/MRR; boolean contract
//! checks are reported separately as gates and never counted as ranks. Cold
//! cases (empty history) are measured, not required; warm cases assert the
//! rank the design contract requires.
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
    title.to_ascii_lowercase().replace([' ', '.'], "-")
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

struct Fixture {
    snap: CatalogSnapshot,
    by_title: HashMap<&'static str, ItemRef>,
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
                let item = item(title);
                by_title.insert(
                    title,
                    ItemRef {
                        plugin,
                        key: item.key.clone(),
                    },
                );
                item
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

fn report(name: &str, ranks: &[Option<usize>]) {
    let n = ranks.len();
    let hit = |k| ranks.iter().flatten().filter(|&&r| r <= k).count() as f64 / n as f64;
    let mrr = ranks.iter().flatten().map(|&r| 1.0 / r as f64).sum::<f64>() / n as f64;
    println!(
        "rank {name}: n={n} hit@1={:.3} hit@3={:.3} mrr={mrr:.3}",
        hit(1),
        hit(3)
    );
}

#[derive(Default)]
struct Ranks {
    all: Vec<Option<usize>>,
    start: usize,
}

impl Ranks {
    fn finish(&mut self, name: &str) {
        report(name, &self.all[self.start..]);
        self.start = self.all.len();
    }

    fn score(&mut self, hits: &[Hit], query: &str, expected: &ItemRef, want: Option<usize>) {
        let rank = rank_of(hits, expected);
        self.all.push(rank);
        if let Some(want) = want {
            assert_eq!(rank, Some(want), "{query:?} -> {expected:?}");
        } else if rank != Some(1) {
            println!("cold miss: {query:?} -> {expected:?}: {rank:?}");
        }
    }
}

#[test]
fn search_ranking_eval() {
    let fixture = fixture();
    let empty = FrecencySnapshot::new();
    let id = |title: &str| &fixture.by_title[title];
    let mut ranks = Ranks::default();

    // Keyword matches with 200 launches must not beat exact titles.
    let cases = [
        ("safari", "Safari", "Arc"),
        ("terminal", "Terminal", "iTerm2"),
        ("notes", "Notes", "Notion"),
        ("calendar", "Calendar", "Microsoft Outlook"),
        ("finder", "Finder", "ForkLift"),
        ("docker", "Docker", "OrbStack"),
        ("xcode", "Xcode", "AppCode"),
    ];
    let (_dir, mut heavy) = frecency();
    for (_, _, distractor) in cases {
        record(&mut heavy, id(distractor), None, 200, NOW);
    }
    for (snapshot, want) in [(&empty, None), (&heavy.snapshot(NOW), Some(1))] {
        for (query, target, _) in cases {
            ranks.score(&fixture.hits(query, snapshot), query, id(target), want);
        }
    }
    ranks.finish("heavy-usage-distraction");

    // All preferences must hold simultaneously, including ca vs cal.
    let pairs = [
        ("sl", "Slack"),
        ("sa", "Safari"),
        ("ca", "Calculator"),
        ("cal", "Calendar"),
        ("te", "Terminal"),
        ("no", "Notes"),
    ];
    let (_dir, mut learned) = frecency();
    for (query, target) in pairs {
        record(&mut learned, id(target), Some(query), 2, NOW);
    }
    for (snapshot, want) in [(&empty, None), (&learned.snapshot(NOW), Some(1))] {
        for (query, target) in pairs {
            ranks.score(&fixture.hits(query, snapshot), query, id(target), want);
        }
    }
    ranks.finish("query-disambiguation");

    for (query, old, new) in [
        ("cal", "Calendar", "Calculator"),
        ("te", "Terminal", "TextEdit"),
    ] {
        let (_dir, mut history) = frecency();
        ranks.score(&fixture.hits(query, &empty), query, id(old), None);
        // One misclick preserves the old habit; the second pick switches it.
        for (chosen, count, target) in [(old, 50, old), (new, 1, old), (new, 1, new)] {
            record(&mut history, id(chosen), Some(query), count, NOW);
            ranks.score(
                &fixture.hits(query, &history.snapshot(NOW)),
                query,
                id(target),
                Some(1),
            );
        }
    }
    let (_dir, mut stale) = frecency();
    record(&mut stale, id("Finder"), None, 100, NOW - 90 * DAY);
    record(&mut stale, id("Finder"), None, 1, NOW);
    record(&mut stale, id("Docker"), None, 8, NOW);
    ranks.score(&fixture.hits("", &empty), "", id("Docker"), None);
    let hits = fixture.hits("", &stale.snapshot(NOW));
    ranks.score(&hits, "", id("Docker"), Some(1));
    assert!(rank_of(&hits, id("Finder")).is_none_or(|rank| rank > 1));
    ranks.finish("habit-switching");

    let suggestions = [
        (
            "quicklinks",
            "g rust",
            "crates-search",
            "Search Rust Crates",
        ),
        ("github", "gh sigil", "repo-sigil", "mholtzscher/sigil"),
        ("github", "gh pr fix", "pr-fix", "Fix PR in sigil"),
        ("aws", "aws prod", "prod-console", "AWS Prod Console"),
        ("gif", "gif cat", "cat-gifs", "Cat GIFs"),
        ("emoji", ":fire", "fire", "Fire Emoji"),
    ];
    let (_dir, mut history) = frecency();
    for title in [
        "GitHub Desktop",
        "Google Chrome",
        "GitHub Search",
        "Google Search",
    ] {
        record(&mut history, id(title), None, 200, NOW);
    }
    // Only the first three have competing catalog keyword matches.
    for (snapshot, cases) in [
        (&empty, &suggestions[..]),
        (&history.snapshot(NOW), &suggestions[..3]),
    ] {
        for &(plugin, query, key, title) in cases {
            let plugin = PluginId(plugin);
            let suggestion = Item::new(key, title, Action::new("Open", Effect::Close));
            let expected = ItemRef {
                plugin,
                key: suggestion.key.clone(),
            };
            let hits = search(
                &fixture.snap,
                vec![(plugin, vec![suggestion])],
                &Query::new(query),
                snapshot,
                100,
            );
            ranks.score(&hits, query, &expected, Some(1));
        }
    }
    ranks.finish("explicit-plugin-syntax");

    for (query, target) in [
        ("opnecode", "OpenCode"),
        ("termianl", "Terminal"),
        ("calcuator", "Calculator"),
        ("safary", "Safari"),
        ("calender", "Calendar"),
        ("sptoify", "Spotify"),
        ("fider", "Finder"),
        ("gostty", "Ghostty"),
    ] {
        ranks.score(&fixture.hits(query, &empty), query, id(target), Some(1));
    }
    let hits = fixture.hits("calendar", &empty);
    assert_eq!(hits[0].item, *id("Calendar"));
    assert!(hits.iter().all(|hit| hit.stratum != Stratum::Typo));
    assert_eq!(rank_of(&fixture.hits("zde", &empty), id("Zed")), None);
    assert!(fixture.hits("zzzzzz", &empty).is_empty());
    ranks.finish("typo-recovery");

    let hits = fixture.hits("", &empty);
    assert_eq!(hits.len(), 100);
    assert!(hits.is_sorted_by(|a, b| a.data.title <= b.data.title));
    for title in ["Calculator", "About Sigil"] {
        assert!(rank_of(&hits, id(title)).is_some());
    }
    for title in ["1Password", "Calculator", "Zed"] {
        ranks.score(&hits, "", id(title), None);
    }
    let (_dir, mut launched) = frecency();
    let apps = ["Warp", "Zed", "Zoom"];
    for title in apps {
        launched.record(id(title), None, NOW);
    }
    let hits = fixture.hits("", &launched.snapshot(NOW));
    for (index, title) in apps.into_iter().enumerate() {
        ranks.score(&hits, "", id(title), Some(index + 1));
    }
    ranks.finish("first-launch-empty-query");
    assert_eq!(ranks.all.len(), 59);
    report("overall", &ranks.all);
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
    frecency.pending_save().unwrap().write().unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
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

    const WARMUP: usize = 50;
    const RUNS: usize = 500;
    println!("workload | runs | warmup | p50_us | p99_us");
    for (label, raw) in [("empty", ""), ("sl", "sl"), ("zzzzzz", "zzzzzz")] {
        let query = Query::new(raw);
        let run = || search(&snapshot, vec![], &query, &frecency, 100);
        for _ in 0..WARMUP {
            std::hint::black_box(run());
        }
        let mut durations = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let started = Instant::now();
            let hits = run();
            durations.push(started.elapsed().as_micros());
            std::hint::black_box(&hits);
        }
        durations.sort_unstable();
        let p50 = durations[RUNS / 2];
        let p99 = durations[RUNS * 99 / 100];
        println!("{label} | {RUNS} | {WARMUP} | {p50} | {p99}");
        assert!(p99 < 2_000, "{label} p99 {p99}us must be < 2000us");
    }
}
