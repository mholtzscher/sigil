use sigil_core::*;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::Arc,
};
use tear_pbt::prelude::*;
mod support;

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

fn subsequence(text: &str, query: &str) -> bool {
    let mut chars = text.chars();
    query.chars().all(|c| chars.any(|ch| ch == c))
}

const PLUGIN_A: PluginId = PluginId("a");

fn find_hit<'a>(hits: &'a [Hit], key: &str) -> (usize, &'a Hit) {
    let pos = hits
        .iter()
        .position(|h| h.item.key.as_str() == key)
        .unwrap_or_else(|| panic!("hit {key} present"));
    (pos, &hits[pos])
}

fn find_hit_opt<'a>(hits: &'a [Hit], key: &str) -> Option<(usize, &'a Hit)> {
    hits.iter()
        .position(|h| h.item.key.as_str() == key)
        .map(|pos| (pos, &hits[pos]))
}

fn alpha_item(key: &str) -> Item {
    Item::new(key, "Alpha", Action::new("Open", Effect::Close))
}

/// Snapshot evaluated at t=1000 with the given usage / affinity scores
/// (plugin "a"), built through the real v2 load path.
fn snapshot_json(usage: &[(&str, f64)], affinity: &[(&str, &str, f64)]) -> FrecencySnapshot {
    let scratch = support::tempdir().unwrap();
    let path = scratch.path().join("history");
    let mut usage_map = serde_json::Map::new();
    for (key, score) in usage {
        usage_map.insert(
            format!("a/{key}"),
            serde_json::json!({"score": score, "at_unix_secs": 1000}),
        );
    }
    let mut affinity_map = serde_json::Map::new();
    for (query, key, score) in affinity {
        let inner = affinity_map
            .entry(*query)
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .unwrap();
        inner.insert(
            format!("a/{key}"),
            serde_json::json!({"score": score, "at_unix_secs": 1000}),
        );
    }
    let seed = serde_json::json!({
        "version": 2,
        "usage": usage_map,
        "affinity": affinity_map,
    });
    fs::write(&path, seed.to_string()).unwrap();
    Frecency::load(&path).snapshot(1000)
}

#[tear_pbt::test]
fn search_contract() {
    let word = || gens::constant_from(["a", "ab", "abc", "b", "ba"]);
    let key = || gens::constant_from(["x", "y", "z", "command/go"]);
    let items = || gens::tuple((key(), word(), word()));
    let plugin = gens::tuple((
        gens::vec(items(), 0..=6),
        gens::unique_vec_by(items(), 0..=2, |row| row.0),
        gens::vec(gens::tuple((key(), gens::u8_range(0..=3))), 0..=3),
    ));
    let queries = gens::constant_from(["a", "ab", "abc", "b", "ba", "", " \t"]);
    property(
        (gens::vec(plugin, 1..=3), queries, gens::usize_range(0..=5)),
        |cx, (inputs, raw, limit)| {
            let query = Query::new(raw);
            let empty = raw.trim().is_empty();
            let mut usage_entries: Vec<(ItemRef, f64)> = vec![];
            let mut suggested = HashMap::new();
            let mut eligible: HashSet<ItemRef> = HashSet::new();
            let mut plugins: Vec<Arc<dyn Plugin>> = vec![];
            let mut catalogs = vec![];
            for (name, (published, suggestions, usage)) in ["a", "b", "c"].into_iter().zip(inputs) {
                let plugin = PluginId(name);
                let id = |key: &str| ItemRef {
                    plugin,
                    key: key.into(),
                };
                let make = |(key, title, keyword): (&str, &str, &str)| {
                    Item::new(key, title, Action::new("Open", Effect::Hud(title.into())))
                        .keyword(keyword)
                };
                for (key, count) in usage {
                    usage_entries.push((id(key), f64::from(count)));
                }
                let matches = suggestions
                    .into_iter()
                    .map(|row| {
                        let item = make(row).subtitle("suggested");
                        if !row.0.starts_with("command/") {
                            eligible.insert(id(row.0));
                        }
                        suggested.insert(id(row.0), item.clone());
                        item
                    })
                    .collect();
                plugins.push(Arc::new(Source(plugin, matches)));
                let rows: Vec<Item> = published
                    .into_iter()
                    .map(|row| {
                        let item = make(row);
                        if !item.key.as_str().starts_with("command/") {
                            eligible.insert(ItemRef {
                                plugin,
                                key: item.key.clone(),
                            });
                        }
                        item
                    })
                    .collect();
                catalogs.push((plugin, rows));
            }
            let history = FrecencySnapshot::from_usage(usage_entries);
            cx.collect(if empty {
                "empty query"
            } else {
                "nonempty query"
            });
            cx.collect(if suggested.is_empty() {
                "without suggestions"
            } else {
                "with suggestions"
            });

            // The registry filters reserved suggestion/catalog keys before calling search.
            let registry = Registry::new(plugins, Arc::new(NoServices)).unwrap();
            registry.start();
            for (plugin, rows) in catalogs {
                registry.host(plugin).publish(rows);
            }
            let run = || registry.search_job(query.clone(), history.clone(), limit)();
            let hits = run();
            assert_eq!(format!("{hits:?}"), format!("{:?}", run()), "determinism");
            assert!(hits.len() <= limit, "limit");
            let mut seen = HashSet::new();
            for (index, hit) in hits.iter().enumerate() {
                assert!(seen.insert(hit.item.clone()), "unique-item");
                assert!(
                    !hit.item.key.as_str().starts_with("command/"),
                    "reserved-key"
                );
                if let Some(item) = suggested.get(&hit.item) {
                    assert_eq!(
                        format!("{:?}", hit.data),
                        format!("{item:?}"),
                        "suggestion-wins"
                    );
                    if !empty {
                        assert_eq!(hit.stratum, Stratum::Suggested, "suggestion-stratum");
                    }
                } else if !empty {
                    // Queries here are at most 3 chars, so typo recovery never fires.
                    assert!(
                        subsequence(&hit.data.title, raw)
                            || hit.data.keywords.iter().any(|k| subsequence(k, raw)),
                        "catalog-match"
                    );
                }
                if empty {
                    assert_eq!(hit.stratum, Stratum::Normal, "empty stratum");
                    assert!(eligible.contains(&hit.item), "eligible item");
                } else {
                    assert_ne!(hit.stratum, Stratum::Latched, "no affinity, no latch");
                }
                if index > 0 {
                    let prev = &hits[index - 1];
                    if empty {
                        let (ua, ub) = (history.usage(&prev.item), history.usage(&hit.item));
                        let tie_ok = prev.data.title.cmp(&hit.data.title)
                            == std::cmp::Ordering::Less
                            || (prev.data.title == hit.data.title
                                && (prev.item.plugin.0.cmp(hit.item.plugin.0)
                                    == std::cmp::Ordering::Less
                                    || (prev.item.plugin == hit.item.plugin
                                        && prev.item.key.as_str().cmp(hit.item.key.as_str())
                                            == std::cmp::Ordering::Less)));
                        assert!(
                            ua > ub || (ua == ub && tie_ok),
                            "empty order used-desc then alpha"
                        );
                    } else {
                        assert!(
                            prev.stratum >= hit.stratum,
                            "stratum monotonicity Suggested>=Latched>=Normal>=Typo"
                        );
                    }
                }
            }
            if empty {
                assert_eq!(
                    hits.len(),
                    limit.min(eligible.len()),
                    "show-all empty query fills limit"
                );
                if limit >= eligible.len() {
                    let got: HashSet<ItemRef> = hits.iter().map(|h| h.item.clone()).collect();
                    assert_eq!(got, eligible, "all catalog items eligible");
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn bounded_boost_latching_and_sensitive_contract() {
    // (input, exact expected boost delta vs the plain item), caps included.
    const USAGE: [(f64, i64); 8] = [
        (0.0, 0),
        (0.5, 7),
        (1.0, 12),
        (3.0, 24),
        (7.0, 36),
        (15.0, 48),
        (16.0, 48),
        (100_000.0, 48),
    ];
    const AFFINITY: [(f64, i64); 8] = [
        (0.0, 0),
        (0.5, 21),
        (1.0, 36),
        (1.84, 54),
        (1.85, 54),
        (2.0, 57),
        (3.0, 60),
        (8.0, 60),
    ];
    property(
        gens::tuple((gens::usize_range(0..=7usize), gens::usize_range(0..=7usize))),
        |_, (usage_idx, affinity_idx)| {
            let (heavy_usage, expected_frecency_boost) = USAGE[usage_idx];
            let (affinity_score, expected_affinity_boost) = AFFINITY[affinity_idx];
            let sensitive = alpha_item("s").sensitive("Private");
            let catalogs = Catalogs::default();
            catalogs.publish(
                PLUGIN_A,
                vec![alpha_item("p"), alpha_item("h"), alpha_item("l"), sensitive],
            );
            let snap = snapshot_json(
                &[("h", heavy_usage), ("s", heavy_usage)],
                &[
                    ("alpha", "l", affinity_score),
                    ("alpha", "s", affinity_score),
                ],
            );
            let hits = search(
                &catalogs.snapshot(),
                vec![],
                &Query::new("alpha"),
                &snap,
                10,
            );
            assert_eq!(hits.len(), 4, "all alpha items match");
            for w in hits.windows(2) {
                assert!(w[0].stratum >= w[1].stratum, "stratum monotonicity");
            }
            let plain = find_hit(&hits, "p").1.score;
            let heavy = find_hit(&hits, "h").1;
            assert_eq!(heavy.stratum, Stratum::Normal, "usage alone never latches");
            assert_eq!(
                heavy.score - plain,
                expected_frecency_boost,
                "exact frecency boost at usage {heavy_usage}"
            );
            let (lpos, latched) = find_hit(&hits, "l");
            assert_eq!(
                latched.score - plain,
                expected_affinity_boost,
                "exact affinity boost at {affinity_score}"
            );
            if affinity_score >= AFFINITY_LATCH_THRESHOLD {
                assert_eq!(latched.stratum, Stratum::Latched, "latched at threshold");
                assert!(
                    lpos < find_hit(&hits, "h").0 && lpos < find_hit(&hits, "p").0,
                    "latched promotion dominates usage"
                );
            } else {
                assert_eq!(
                    latched.stratum,
                    Stratum::Normal,
                    "below threshold not latched"
                );
            }
            let sens = find_hit(&hits, "s").1;
            assert_eq!(sens.stratum, Stratum::Normal, "sensitive never latches");
            assert_eq!(
                sens.score, plain,
                "sensitive gets zero frecency and affinity boost"
            );

            // Empty query: sensitive usage is suppressed to zero; everyone else
            // is ordered by descending usage then title/plugin/key.
            let empty_hits = search(&catalogs.snapshot(), vec![], &Query::new(""), &snap, 10);
            assert_eq!(empty_hits.len(), 4, "empty query shows all");
            assert!(
                empty_hits.iter().all(|h| h.stratum == Stratum::Normal),
                "empty stratum"
            );
            assert_eq!(
                find_hit(&empty_hits, "h").1.score,
                (heavy_usage * 1000.0).round() as i64,
                "empty score is usage*1000"
            );
            assert_eq!(
                find_hit(&empty_hits, "s").1.score,
                0,
                "sensitive empty score zero"
            );
            if heavy_usage > 0.0 {
                assert!(
                    find_hit(&empty_hits, "h").0 < find_hit(&empty_hits, "p").0,
                    "used item before unused on empty query"
                );
            }

            // Suggestion dominance: a zero-score suggestion still outranks
            // latched/normal catalog matches.
            let sugg_catalogs = Catalogs::default();
            sugg_catalogs.publish(PLUGIN_A, vec![alpha_item("p"), alpha_item("l")]);
            let with_sugg = search(
                &sugg_catalogs.snapshot(),
                vec![(
                    PLUGIN_A,
                    vec![Item::new("sugg", "Zzz", Action::new("Open", Effect::Close))],
                )],
                &Query::new("alpha"),
                &snap,
                10,
            );
            assert_eq!(with_sugg[0].item.key.as_str(), "sugg", "suggestion first");
            assert_eq!(
                with_sugg[0].stratum,
                Stratum::Suggested,
                "suggestion stratum"
            );
            assert_eq!(
                with_sugg[0].score, 0,
                "suggestion without lexical match scores zero"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn typo_recovery_contract() {
    let scenario = gens::tuple((
        gens::constant_from(["opencode", "safari", "firefox", "terminal", "calendar"]),
        gens::usize_range(0..=5usize),
        gens::constant_from([4usize, 5, 6, 8]),
        gens::usize_range(0..=2usize),
    ));
    property(scenario, |_, (word, swap_start, swap_len, osa_kind)| {
        let capitalize = |s: &str| {
            let mut chars = s.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        };
        let make =
            |key: &str, title: &str| Item::new(key, title, Action::new("Open", Effect::Close));
        let run = |items: Vec<Item>, query: &str, limit: usize| {
            let catalogs = Catalogs::default();
            catalogs.publish(PLUGIN_A, items);
            search(
                &catalogs.snapshot(),
                vec![],
                &Query::new(query),
                &FrecencySnapshot::new(),
                limit,
            )
        };
        let word_chars: Vec<char> = word.chars().collect();
        let foreign: char = ['x', 'q', 'z', 'j', 'v']
            .into_iter()
            .find(|c| !word.contains(*c))
            .expect("a foreign char");

        // TypoSwap: adjacent transposition of the title prefix.
        let effective_len = swap_len.min(word_chars.len());
        let swap_pos = (swap_start..effective_len.saturating_sub(1))
            .find(|&i| i + 1 < effective_len && word_chars[i] != word_chars[i + 1]);
        if let Some(i) = swap_pos {
            let mut qchars: Vec<char> = word_chars[..effective_len].to_vec();
            qchars.swap(i, i + 1);
            let query: String = qchars.iter().collect();
            let hits = run(
                vec![
                    make("target", &capitalize(word)),
                    make("comp", &capitalize(&query)),
                ],
                &query,
                10,
            );
            match find_hit_opt(&hits, "target") {
                Some((pos, hit)) => {
                    if effective_len >= 5 {
                        assert_eq!(hit.stratum, Stratum::Normal, "typoswap in Normal");
                        if !subsequence(word, &query) {
                            // Definite lexical miss + empty snapshot: score is the bare swap base.
                            assert_eq!(hit.score, 12 * effective_len as i64, "typoswap base score");
                        }
                        let (cpos, comp) =
                            find_hit_opt(&hits, "comp").expect("real prefix match present");
                        assert_eq!(comp.stratum, Stratum::Normal, "real match Normal");
                        assert!(cpos < pos, "typoswap below real prefix match");
                    } else if !subsequence(word, &query) {
                        // Observable case: no Nucleo match, so a Normal hit
                        // could only have come from TypoSwap (gated at len>=5).
                        assert_ne!(hit.stratum, Stratum::Normal, "len<5 never swaps");
                    }
                }
                None => {
                    assert!(effective_len < 5, "len>=5 swap must match");
                }
            }
        }

        // TypoOsa1: substitution/insertion with a foreign char (absent from the title),
        // so neither Nucleo nor TypoSwap can fire on the target alone.
        let osa_query: String = match osa_kind {
            0 => format!("{}{foreign}", &word[..word.len() - 1]),
            1 => format!("{word}{foreign}"),
            _ => format!("{}{foreign}", &word[..3]),
        };
        let hits = run(vec![make("target", &capitalize(word))], &osa_query, 10);
        let (_, hit) = find_hit_opt(&hits, "target").expect("osa1 target alone must surface");
        assert_eq!(hit.stratum, Stratum::Typo, "osa1 fallback stratum");
        assert!(hits.len() <= 2, "osa1 results capped");
        assert!(
            hits.iter().all(|h| h.stratum == Stratum::Typo),
            "osa1 only when higher strata empty"
        );
        let gated = run(
            vec![
                make("target", &capitalize(word)),
                make("comp", &capitalize(&osa_query)),
            ],
            &osa_query,
            10,
        );
        assert!(
            find_hit_opt(&gated, "target").is_none(),
            "osa1 gated off when a real match exists"
        );
        let (_, comp) = find_hit_opt(&gated, "comp").expect("exact competitor present");
        assert_eq!(comp.stratum, Stratum::Normal, "competitor is a real match");

        // Cap: many OSA-1 candidates collapse to at most limit.min(2) unique hits.
        let cap_query = format!("{}{foreign}", &word[..word.len() - 1]);
        let variants: Vec<Item> = ["a", "e", "i", "o", "u", "z"]
            .iter()
            .filter(|last| !last.starts_with(foreign))
            .enumerate()
            .map(|(index, last)| {
                let title = format!("{}{}", &word[..word.len() - 1], last);
                make(&format!("v{index}"), &capitalize(&title))
            })
            .collect();
        let capped = run(variants, &cap_query, 10);
        assert!(!capped.is_empty(), "cap scenario has candidates");
        assert!(capped.len() <= 2, "at most limit.min(2) typo hits");
        assert!(
            capped.iter().all(|h| h.stratum == Stratum::Typo),
            "cap stratum"
        );
        let unique: HashSet<&str> = capped.iter().map(|h| h.item.key.as_str()).collect();
        assert_eq!(unique.len(), capped.len(), "typo hits unique");

        // Multi-term queries never trigger typo recovery.
        let multi = format!("{cap_query} extra");
        let hits = run(vec![make("target", &capitalize(word))], &multi, 10);
        assert!(
            hits.iter().all(|h| h.stratum != Stratum::Typo),
            "multi-term never typo"
        );
        assert!(
            find_hit_opt(&hits, "target").is_none(),
            "multi-term typo suppressed"
        );

        // Queries shorter than 4 never trigger OSA-1.
        let short = format!("{}{foreign}", &word[..2]);
        let hits = run(vec![make("target", &capitalize(word))], &short, 10);
        assert!(find_hit_opt(&hits, "target").is_none(), "len<4 never osa1");

        // Fixed case/unicode pins (title, query, stratum, exact score; 0 = boost-only typo).
        // Swap queries are definite lexical misses, so Normal hits carry the bare 12*len base.
        for (title, query, stratum, score) in [
            ("Terminal", "Treminal", Stratum::Normal, 96),
            ("OpenCode", "OPNECODE", Stratum::Normal, 96),
            ("Éclair", "Écliar", Stratum::Normal, 72),
            ("Éclair", "écliar", Stratum::Normal, 72),
            ("Safari", "SAFARY", Stratum::Typo, 0),
            ("Éclair", "Éclaxr", Stratum::Typo, 0),
            ("Éclair", "éclaxr", Stratum::Typo, 0),
        ] {
            assert!(
                !subsequence(&title.to_lowercase(), &query.to_lowercase()),
                "fixed case {query} is a lexical miss"
            );
            let hits = run(vec![make("target", title)], query, 10);
            let (_, hit) = find_hit_opt(&hits, "target")
                .unwrap_or_else(|| panic!("fixed case {query} on {title} must hit"));
            assert_eq!(hit.stratum, stratum, "fixed case {query} stratum");
            assert_eq!(hit.score, score, "fixed case {query} score");
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn command_keywords_reach_root_search() {
    struct Commands(Manifest);
    impl Plugin for Commands {
        fn manifest(&self) -> Manifest {
            self.0.clone()
        }
    }
    let command = gens::tuple((
        gens::constant_from(["find", "open", "list"]),
        gens::constant_from(["Repositories", "Pull Requests", "Issues"]),
        gens::vec(gens::constant_from(["github", "GitHub", "gh"]), 0..=4),
    ));
    property(
        gens::unique_vec_by(command, 1..=3, |row| row.0),
        |_, rows| {
            let mut manifest = Manifest::new("test", "Test");
            for (id, title, keywords) in &rows {
                let command = keywords
                    .iter()
                    .copied()
                    .fold(Command::view(id, title), Command::keyword);
                manifest = manifest.command(command);
            }
            let registry =
                Registry::new(vec![Arc::new(Commands(manifest))], Arc::new(NoServices)).unwrap();
            registry.start();
            let search =
                |q: &str| registry.search_job(Query::new(q), FrecencySnapshot::new(), rows.len())();
            let all = search("");
            assert_eq!(all.len(), rows.len(), "published command count");
            for (id, _, keywords) in &rows {
                let key = format!("command/{id}");
                let hit = all
                    .iter()
                    .find(|h| h.item.key.as_str() == key)
                    .expect("published command");
                assert_eq!(&hit.data.keywords, keywords, "published keywords");
                for keyword in keywords {
                    assert!(
                        search(keyword).iter().any(|h| h.item == hit.item),
                        "keyword {keyword} finds {id}"
                    );
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn attention_preserved_without_changing_tied_ranking() {
    let attention = || {
        gens::constant_from([
            None,
            Some(Attention::Important),
            Some(Attention::TimeSensitive),
            Some(Attention::Critical),
        ])
    };
    let catalog = [("x", "a"), ("y", "a"), ("z", "a"), ("w", "a")];
    property(
        (attention(), attention(), attention(), attention()),
        |_, (x, y, z, w)| {
            let plugin = PluginId("a");
            let marks = [x, y, z, w];
            let build = |annotated: bool| -> Vec<Item> {
                let mut items = Vec::new();
                for ((key, title), mark) in catalog.iter().zip(marks) {
                    let item = Item::new(*key, *title, Action::new("Open", Effect::Close));
                    items.push(match (annotated, mark) {
                        (true, Some(attention)) => item.attention(attention),
                        _ => item,
                    });
                }
                items
            };
            let plain = build(false);
            assert!(
                plain.iter().all(|item| item.attention.is_none()),
                "default-attention"
            );
            let run = |items: Vec<Item>| {
                let registry =
                    Registry::new(vec![Arc::new(Source(plugin, vec![]))], Arc::new(NoServices))
                        .unwrap();
                registry.start();
                registry.host(plugin).publish(items);
                registry.search_job(Query::new("a"), FrecencySnapshot::new(), catalog.len())()
            };
            let (base, hits) = (run(plain), run(build(true)));
            assert_eq!(hits.len(), catalog.len(), "all-tied-items-returned");
            assert_eq!(
                hits.iter()
                    .map(|h| (h.item.clone(), h.stratum, h.score))
                    .collect::<Vec<_>>(),
                base.iter()
                    .map(|h| (h.item.clone(), h.stratum, h.score))
                    .collect::<Vec<_>>(),
                "attention-ranking-stratum-score-identity"
            );
            for hit in &hits {
                let at = catalog
                    .iter()
                    .position(|(key, _)| *key == hit.item.key.as_str())
                    .expect("hit from fixed catalog");
                assert_eq!(hit.data.attention, marks[at], "attention-preserved");
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
