use super::*;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicI64,
};
use tear_pbt::prelude::*;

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

const ID: PluginId = PluginId("clipboard");
const DAY: i64 = 86400;

fn open(dir: &Path, clock: Arc<AtomicI64>) -> (Registry, Clipboard, Box<dyn View>) {
    let plugin = Clipboard::with_clock(
        Settings {
            max_entries: Some(2),
            max_age_days: 30,
            ignore_apps: vec!["skip".into()],
        },
        move || clock.load(Ordering::Relaxed),
    );
    let registry = Registry::new(
        vec![Arc::new(Clipboard(plugin.0.clone()))],
        Arc::new(Inline(dir.into())),
    )
    .unwrap();
    registry.start();
    let view = registry
        .open(&CommandRef {
            plugin: ID,
            command: CommandId("history"),
        })
        .outcome
        .unwrap();
    (registry, plugin, view)
}

fn rows(dir: &Path) -> Vec<Vec<rusqlite::types::Value>> {
    let db = rusqlite::Connection::open(dir.join("history.sqlite3")).unwrap();
    db.prepare("SELECT * FROM history ORDER BY id")
        .unwrap()
        .query_map([], |r| {
            (0..r.as_ref().column_count()).map(|i| r.get(i)).collect()
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn scan(dir: &Path, secrets: &[Vec<u8>]) {
    for file in fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        if path.is_dir() {
            scan(&path, secrets);
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        for secret in secrets {
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret),
                "private-bytes-on-disk: {path:?}"
            );
        }
    }
}

// RGB and opaque RGBA represent the same pixel. Mark private encodings
// separately so even a matching public image cannot mask a disk leak.
fn png(alpha: bool, private: bool) -> Vec<u8> {
    let mut bytes = vec![];
    let mut enc = png::Encoder::new(&mut bytes, 1, 1);
    enc.set_color(if alpha {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    if private {
        enc.add_text_chunk("Comment".into(), "private-image-marker".into())
            .unwrap();
    }
    enc.write_header()
        .unwrap()
        .write_image_data(if alpha { &[1, 2, 3, 255] } else { &[1, 2, 3] })
        .unwrap();
    bytes
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Text(usize),
    Image(bool),
    Concealed,
    Ignored,
    Toggle,
    Advance(i64),
    Delete,
    Clear,
    Restart,
}

fn items(view: &dyn View) -> impl Iterator<Item = &Item> {
    let Screen::List { sections } = view.screen() else {
        panic!("history-list")
    };
    sections.iter().flat_map(|s| &s.items)
}

#[tear_pbt::test]
fn clipboard_history() {
    use Step::*;
    let steps = gens::constant_from([
        Text(0),
        Text(1),
        Text(2),
        Image(false),
        Image(true),
        Concealed,
        Ignored,
        Toggle,
        Toggle,
        Advance(0),
        Advance(1),
        Advance(40),
        Delete,
        Clear,
        Restart,
    ]);
    let report = property(gens::vec(steps, 1..=12), |cx, steps| {
        let dir = crate::test_support::test_dir();
        let data = dir.path().join("clipboard");
        let clock = Arc::new(AtomicI64::new(100));
        let (mut registry, mut plugin, mut view) = open(dir.path(), clock.clone());
        let mut private = false;
        let mut secrets = vec![
            b"concealed-marker".to_vec(),
            b"ignored-marker".to_vec(),
            b"private-image-marker".to_vec(),
        ];
        for step in steps {
            let before = rows(&data);
            let mut deleted = None;
            let mut copied = None;
            match step {
                Text(_) | Image(_) => {
                    let clip = match step {
                        Text(index) => {
                            let value = format!(
                                "{}-text-{index}",
                                if private { "private" } else { "public" }
                            );
                            if private {
                                secrets.push(value.as_bytes().to_vec());
                            }
                            copied = Some(value.clone());
                            Clip::text(value)
                        }
                        Image(alpha) => {
                            let bytes = png(alpha, private);
                            if private {
                                secrets.push(bytes.clone());
                            }
                            copied = Some("Image (1x1)".into());
                            Clip {
                                image_png: Some(bytes.into()),
                                ..Default::default()
                            }
                        }
                        _ => unreachable!(),
                    };
                    cx.collect(match (private, matches!(step, Image(_))) {
                        (true, true) => "private image",
                        (true, false) => "private text",
                        (false, true) => "saved image",
                        (false, false) => "saved text",
                    });
                    clock.fetch_add(1, Ordering::Relaxed);
                    registry.dispatch(&Event::ClipboardChanged(clip));
                    if private {
                        assert_eq!(rows(&data), before, "private-copy-preserves-rows");
                    }
                }
                Concealed | Ignored => {
                    let concealed = matches!(step, Concealed);
                    cx.collect(if concealed { "concealed" } else { "ignored" });
                    registry.dispatch(&Event::ClipboardChanged(Clip {
                        concealed,
                        source_app: (!concealed).then(|| "skip".into()),
                        ..Clip::text(if concealed {
                            "concealed-marker"
                        } else {
                            "ignored-marker"
                        })
                    }));
                    assert_eq!(rows(&data), before, "skipped-copy-preserves-rows");
                }
                Toggle => {
                    private = !private;
                    plugin.perform(Payload("toggle-incognito".into()), &registry.host(ID));
                }
                Advance(days) => {
                    if days == 40 {
                        cx.collect("40 days");
                    }
                    clock.fetch_add(days * DAY, Ordering::Relaxed);
                    registry.dispatch(&Event::PanelShown);
                }
                Delete | Clear => {
                    let clear = matches!(step, Clear);
                    if let Some(item) = items(&*view).next() {
                        let title = if clear {
                            "Delete All History"
                        } else {
                            "Delete"
                        };
                        cx.collect(title);
                        let action = item.actions.iter().find(|a| a.title == title).unwrap();
                        let Run::Plugin(payload) = &action.run else {
                            panic!("delete-action")
                        };
                        deleted = Some((item.key.clone(), payload.clone()));
                    }
                    if let Some((_, payload)) = &deleted {
                        view.perform(payload.clone(), &registry.host(ID));
                    }
                }
                Restart => {
                    cx.collect(if private {
                        "private restart"
                    } else {
                        "restart"
                    });
                    drop((registry, plugin, view));
                    (registry, plugin, view) = open(dir.path(), clock.clone());
                    assert_eq!(rows(&data), before, "restart-preserves-rows");
                }
            }
            view.poll();
            scan(&data, &secrets);
            assert_eq!(
                plugin.0.enabled.load(Ordering::Acquire),
                private,
                "incognito-flag"
            );
            let snapshot = plugin.0.snapshot();
            let mut counts = [0; 2];
            let mut seen = HashSet::new();
            assert_eq!(items(&*view).count(), snapshot.len(), "view-size");
            for item in items(&*view) {
                let entry = snapshot
                    .iter()
                    .find(|e| e.id == item.key.as_str())
                    .expect("view-entry");
                let temporary = entry.id.starts_with('i');
                assert!(
                    !temporary || (private && !matches!(step, Restart)),
                    "private-lifetime"
                );
                assert!(
                    clock.load(Ordering::Relaxed) - entry.used <= 30 * DAY,
                    "max-age"
                );
                counts[temporary as usize] += 1;
                // The contract allows matching content across the two sections.
                assert!(
                    seen.insert((temporary, &item.title)),
                    "unique-content-per-section"
                );
                assert!(
                    !matches!(item.title.as_str(), "concealed-marker" | "ignored-marker"),
                    "skipped-content"
                );
                assert!(
                    !deleted.as_ref().is_some_and(|(key, _)| key == &item.key),
                    "deleted-entry"
                );
            }
            assert!(counts.iter().all(|&n| n <= 2), "max-entries");
            assert_eq!(counts[0], rows(&data).len(), "saved-view-count");
            if let Some(title) = copied {
                assert!(seen.contains(&(private, &title)), "copy-visible");
            }
            if matches!(step, Clear) {
                assert!(snapshot.is_empty(), "delete-all");
            }
        }
    })
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn bounded_incognito_images() {
    let cases = gens::tuple((
        gens::usize_range(1..=4),
        gens::usize_range(0..=2),
        gens::vec(gens::usize_range(0..=6), 1..=18),
    ));
    property(cases, |_, (count, offset, steps)| {
        let dir = crate::test_support::test_dir();
        let settings = Settings::default();
        let mut store = Store::open(dir.path().into(), &settings, 0).unwrap();
        store.update(Job::Toggle(true), &settings).unwrap();
        let images = [1, 16, 256, 4096].map(|width| view_props::image(width, 42, false));
        let sizes = images
            .each_ref()
            .map(|c| c.image_png.as_ref().unwrap().len());
        assert!(sizes[0] < sizes[3], "varied PNG sizes");
        let budget = sizes[..count].iter().sum::<usize>() + offset - 1;
        store.image_budget = budget;
        let resident = |ids: &[usize]| ids.iter().filter_map(|&id| sizes.get(id)).sum::<usize>();
        let mut expected = Vec::new();
        // Exercise the chosen boundary before random captures, bumps and deletes.
        for step in (0..count).chain(steps) {
            if step == 6 {
                if let Some(e) = store.snapshot().first() {
                    store.update(Job::Delete(e.id.clone()), &settings).unwrap();
                    expected.remove(0);
                }
            } else {
                let clip = if step < 4 {
                    images[step].clone()
                } else {
                    Clip::text(step.to_string())
                };
                store.update(Job::Capture(clip, 0), &settings).unwrap();
                expected.retain(|&v| v != step);
                expected.insert(0, step);
                while resident(&expected) > budget {
                    expected.remove(expected.iter().rposition(|&v| v < 4).unwrap());
                }
            }
            let snapshot = store.snapshot();
            let bytes: usize = snapshot
                .iter()
                .filter_map(|e| e.clip.image_png.as_ref())
                .map(|p| p.len())
                .sum();
            assert!(bytes <= budget, "image budget");
            assert_eq!(bytes, resident(&expected), "resident PNG bytes");
            let actual = snapshot
                .iter()
                .map(|e| match &e.clip.text {
                    Some(text) => text.parse::<usize>().unwrap(),
                    None => images
                        .iter()
                        .position(|c| c.image_png == e.clip.image_png)
                        .unwrap(),
                })
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "oldest images evicted first");
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
