use super::*;
use sigil_core::{PluginId, Registry, Run, Services};
use std::{collections::HashSet, path::PathBuf};
use tear_pbt::prelude::*;

#[path = "../../clipboard/src/test_support.rs"]
// reload_props imports this module privately; only its directory helper is needed here.
#[allow(dead_code, clippy::duplicate_mod)]
mod test_support;

fn keys(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.key.as_str()).collect()
}

#[tear_pbt::test]
fn ranked_search_and_suggestions() {
    let plugin = Emoji::new(Settings::default());
    let words = gens::constant_from([
        "fire", "face", "fi", "engine", "heart", "red", "eyes", "man", "woman", "flag", "cat",
        "hand", "animals", "people", "banana", "smile", "xyzzy", "+1", "thumbsup", "a",
    ]);
    let synonyms = gens::constant_from([
        ("flame", "🔥"),
        ("lol", "😂"),
        ("approve", "👍"),
        ("dislike", "👎"),
        ("please", "🙏"),
        ("celebrate", "🎉"),
        ("love", "❤️"),
    ]);
    property(
        (gens::vec(words, 1..=3), synonyms),
        |cx, (terms, (alias, key))| {
            let q = terms.join(" ");
            let hits = plugin.results(&q, usize::MAX);
            let got = keys(&hits);
            let set: HashSet<_> = got.iter().copied().collect();
            assert_eq!(set.len(), got.len());
            cx.collect(match got.len() {
                0 => "empty",
                1..=8 => "short",
                _ => "capped",
            });
            // Multi-word search is the intersection, independent of word order.
            if terms.len() > 1 {
                cx.collect("multiple words");
                let singles: Vec<_> = terms
                    .iter()
                    .map(|w| plugin.results(w, usize::MAX))
                    .collect();
                let mut common: HashSet<_> = keys(&singles[0]).into_iter().collect();
                for single in &singles[1..] {
                    let words: HashSet<_> = keys(single).into_iter().collect();
                    common.retain(|k| words.contains(k));
                }
                assert_eq!(set, common);
            }
            // Exact and prefix bands precede every other hit in Unicode order.
            let mut exact = vec![];
            let mut prefixes = vec![];
            for g in emojis::iter() {
                let mut names = std::iter::once(g.name())
                    .chain(g.shortcodes())
                    .map(str::to_lowercase);
                if names.clone().any(|n| n == q) {
                    exact.push(g.as_str());
                } else if names.clone().any(|n| n.starts_with(&q)) {
                    prefixes.push(g.as_str());
                } else if names.any(|n| n.contains(&q)) {
                    assert!(set.contains(g.as_str()));
                }
            }
            if !exact.is_empty() {
                cx.collect("exact");
            }
            if !prefixes.is_empty() {
                cx.collect("prefix");
            }
            exact.extend(prefixes);
            assert!(got.starts_with(&exact));
            assert!(keys(&plugin.results(alias, usize::MAX)).contains(&key));
            assert!(plugin.suggest(&Query::new(&q)).is_empty());
            for marked in [
                format!(":{}:", q.to_uppercase()),
                format!(":{q}"),
                format!("{q} EMOJI"),
            ] {
                assert_eq!(
                    keys(&plugin.suggest(&Query::new(&marked))),
                    &got[..got.len().min(8)]
                );
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

struct Queue {
    root: PathBuf,
    jobs: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}
impl Services for Queue {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        self.jobs.lock().unwrap().push(job);
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.root.clone()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}
impl Queue {
    fn run(&self, index: usize) {
        let job = {
            let mut jobs = self.jobs.lock().unwrap();
            let n = jobs.len();
            jobs.remove(index % n)
        };
        job();
    }
}

fn grid(view: &dyn View) -> &[Section] {
    let Screen::Grid {
        columns: 12,
        sections,
    } = view.screen()
    else {
        panic!()
    };
    sections
}

fn snapshot(view: &mut dyn View) -> Vec<String> {
    view.poll();
    let first = &grid(view)[0];
    if first.title.as_deref() != Some("Recent") {
        return vec![];
    }
    let recent = keys(&first.items);
    assert!(recent.len() <= 24);
    assert_eq!(recent.iter().collect::<HashSet<_>>().len(), recent.len());
    recent.into_iter().map(str::to_owned).collect()
}

#[tear_pbt::test]
fn recent_grid_and_load_order() {
    let tones = gens::constant_from([
        "default",
        "light",
        "medium-light",
        "medium",
        "medium-dark",
        "dark",
    ]);
    let step = gens::tuple((
        gens::usize_range(0..=28),
        gens::usize_range(0..=2),
        gens::usize_range(0..=8),
    ));
    property(
        (tones, gens::usize_range(0..=25), gens::vec(step, 1..=12)),
        |cx, (tone, count, steps)| {
            cx.collect(tone);
            let settings = serde_json::from_value(serde_json::json!({"skin_tone":tone})).unwrap();
            let target = match tone {
                "light" => emojis::SkinTone::Light,
                "medium-light" => emojis::SkinTone::MediumLight,
                "medium" => emojis::SkinTone::Medium,
                "medium-dark" => emojis::SkinTone::MediumDark,
                "dark" => emojis::SkinTone::Dark,
                _ => emojis::SkinTone::Default,
            };
            let variant = |g: &'static Glyph| {
                g.skin_tones()
                    .and_then(|mut tones| tones.find(|v| v.skin_tone() == Some(target)))
                    .unwrap_or(g)
                    .as_str()
            };
            let dir = test_support::test_dir();
            let queue = Arc::new(Queue {
                root: dir.path().into(),
                jobs: Mutex::default(),
            });
            let plugin = Arc::new(Emoji::new(settings));
            let registry = Registry::new(vec![plugin.clone()], queue.clone()).unwrap();
            let host = registry.host(PluginId("emoji"));
            let path = host.data_dir().join("recent.json");
            let pool: Vec<_> = ["👍", "🔥", "🙏", "👎"]
                .into_iter()
                .map(|s| emojis::get(s).unwrap())
                .chain(emojis::iter().take(25))
                .collect();
            let saved: Vec<_> = pool[..count].iter().map(|g| g.as_str()).collect();
            fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
            registry.start();
            let mut view = plugin.open(&CommandId("pick"), host.clone()).unwrap();
            assert_eq!(
                plugin.suggest(&Query::new(":thumbsup"))[0].key.as_str(),
                variant(pool[0])
            );
            let run_worker = |view: &mut dyn View, index, loaded: &mut bool| {
                let before = snapshot(view);
                queue.run(index);
                let after = snapshot(view);
                if *loaded {
                    assert_eq!(after, before);
                } else {
                    assert!(after.starts_with(&before));
                    let saved = pool[..count].iter().copied().map(variant);
                    let remaining = saved.filter(|key| !before.iter().any(|s| s == key));
                    assert!(
                        after[before.len()..]
                            .iter()
                            .map(String::as_str)
                            .eq(remaining.take(24 - before.len()))
                    );
                    *loaded = true;
                }
            };
            let mut loaded = false;
            let mut picked = false;
            for (index, action, worker) in steps {
                let before = snapshot(&mut *view);
                let key = variant(pool[index]);
                let entry = grid(&*view)
                    .iter()
                    .flat_map(|s| &s.items)
                    .find(|i| i.key.as_str() == key)
                    .unwrap();
                let run = entry.actions.iter().nth(action).unwrap().run.clone();
                if action == 2 {
                    let Run::Effect(Effect::Copy(c)) = run else {
                        panic!()
                    };
                    assert_eq!(c.text.as_deref(), Some(entry.title.as_str()));
                } else {
                    if !loaded {
                        cx.collect("pick before load");
                    }
                    if before.iter().any(|k| k == key) {
                        cx.collect("repeat");
                    }
                    picked = true;
                    let Run::Plugin(payload) = run else { panic!() };
                    let Outcome::Done(effects) = view.perform(payload, &host) else {
                        panic!()
                    };
                    let c = match (action, effects.as_slice()) {
                        (0, [Effect::Paste(c)]) | (1, [Effect::Copy(c)]) => c,
                        _ => panic!(),
                    };
                    assert_eq!(c.text.as_deref(), Some(key));
                }
                let after = snapshot(&mut *view);
                if action == 2 {
                    assert_eq!(after, before);
                    view.perform(Payload(format!("invalid:{key}").into()), &host);
                    assert_eq!(snapshot(&mut *view), before);
                } else {
                    assert_eq!(after[0], key);
                    if before.len() == 24 || before.contains(&after[0]) {
                        assert_eq!(after.len(), before.len());
                    } else {
                        assert_eq!(after.len(), before.len() + 1);
                    }
                    let mut others = before.iter().filter(|k| *k != key);
                    for remaining in &after[1..] {
                        assert_eq!(others.next(), Some(remaining));
                    }
                }
                if worker > 3 && !queue.jobs.lock().unwrap().is_empty() {
                    if !loaded && worker % queue.jobs.lock().unwrap().len() != 0 {
                        cx.collect("save first");
                    }
                    run_worker(&mut *view, worker, &mut loaded);
                }
            }
            while !queue.jobs.lock().unwrap().is_empty() {
                run_worker(&mut *view, 0, &mut loaded);
            }
            let recent = snapshot(&mut *view);
            if recent.len() == 24 {
                cx.collect("full");
            }
            if picked {
                let disk: Vec<String> = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
                assert_eq!(disk, recent);
            }
            let reopened = Emoji::new(Settings {
                skin_tone: plugin.tone,
            });
            reopened.start(host.clone());
            queue.run(0);
            let mut reloaded = reopened.open(&CommandId("pick"), host).unwrap();
            assert_eq!(snapshot(&mut *reloaded), recent);
            let sections = grid(&*view);
            let mut seen = HashSet::new();
            for item in sections.iter().flat_map(|s| &s.items) {
                assert!(seen.insert(item.key.as_str()));
                assert!(matches!(&item.icon,Icon::Emoji(s) if s.as_ref()==item.key.as_str()));
            }
            let groups = if recent.is_empty() {
                sections
            } else {
                assert_eq!(sections[0].title.as_deref(), Some("Recent"));
                assert_eq!(keys(&sections[0].items), recent);
                &sections[1..]
            };
            assert_eq!(groups.len(), Group::iter().count());
            for (section, group) in groups.iter().zip(Group::iter()) {
                let want: Vec<_> = group
                    .emojis()
                    .map(variant)
                    .filter(|k| !recent.iter().any(|s| s == *k))
                    .collect();
                assert_eq!(keys(&section.items), want);
            }
        },
    )
    // Grow a legacy full history, then exercise eviction from two full rows.
    .example(("default", 16, vec![(16, 0, 0)]))
    .example(("default", 24, vec![(0, 2, 4), (24, 1, 0)]))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
