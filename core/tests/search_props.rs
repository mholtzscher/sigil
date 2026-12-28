use sigil_core::*;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};
use tear_pbt::prelude::*;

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
            let mut history = FrecencySnapshot::new();
            let mut suggested = HashMap::new();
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
                    history.insert(id(key), f64::from(count));
                }
                let matches = suggestions
                    .into_iter()
                    .map(|row| {
                        let item = make(row).subtitle("suggested");
                        suggested.insert(id(row.0), item.clone());
                        item
                    })
                    .collect();
                plugins.push(Arc::new(Source(plugin, matches)));
                catalogs.push((plugin, published.into_iter().map(make).collect()));
            }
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

            // The registry filters reserved suggestion keys before calling search.
            let registry = Registry::new(plugins, Arc::new(NoServices)).unwrap();
            registry.start();
            for (plugin, rows) in catalogs {
                registry.host(plugin).publish(rows);
            }
            let run = || registry.search_job(query.clone(), history.clone(), limit)();
            let hits = run();
            // Hit and Item have no PartialEq; Debug includes the score and all item fields.
            assert_eq!(format!("{hits:?}"), format!("{:?}", run()), "determinism");
            assert!(hits.len() <= limit, "limit");
            let mut seen = HashSet::new();
            let mut previous = f64::INFINITY;
            for hit in hits {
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
                } else if !empty {
                    assert!(
                        subsequence(&hit.data.title, raw)
                            || hit.data.keywords.iter().any(|k| subsequence(k, raw)),
                        "catalog-match"
                    );
                }
                if empty {
                    let usage = history.get(&hit.item).copied().unwrap_or_default();
                    assert!(usage > 0., "positive-frecency");
                    assert!(usage <= previous, "descending-frecency");
                    previous = usage;
                }
            }
        },
    )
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
                    .map(|h| (h.item.clone(), h.score))
                    .collect::<Vec<_>>(),
                base.iter()
                    .map(|h| (h.item.clone(), h.score))
                    .collect::<Vec<_>>(),
                "attention-ranking-score-identity"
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
