use super::*;
use std::path::PathBuf;
use tear_pbt::prelude::*;

type Work = Box<dyn FnOnce() + Send>;
struct Workers {
    root: tempfile::TempDir,
    jobs: Mutex<Vec<Work>>,
}
impl Workers {
    fn take(&self) -> Vec<Work> {
        std::mem::take(&mut *self.jobs.lock().unwrap())
    }
    fn drain(&self) {
        for job in self.take().into_iter().rev() {
            job()
        }
    }
}
impl Services for Workers {
    fn spawn(&self, job: Work) {
        self.jobs.lock().unwrap().push(job)
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        self.root.path().into()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

use std::{fs, path::Path, sync::atomic::AtomicI64};
const ID: PluginId = PluginId("clipboard");

fn disk(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = vec![dir.join("history.sqlite3")];
    files.extend(
        fs::read_dir(dir.join("images"))
            .unwrap()
            .map(|f| f.unwrap().path()),
    );
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let bytes = fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect()
}

fn saved(p: &Clipboard) -> Vec<(String, String, i64)> {
    p.0.snapshot()
        .iter()
        .filter(|e| !e.id.starts_with('i'))
        .map(|e| (e.id.clone(), e.hash.clone(), e.used))
        .collect()
}

fn plugin(clock: &Arc<AtomicI64>, age: u32, count: u32, ignore: bool) -> Arc<Clipboard> {
    let settings: Settings = serde_json::from_value(serde_json::json!({
        "max_age_days":age,"max_entries":count,"ignore_apps":if ignore {vec!["App"]} else {vec![]}
    }))
    .unwrap();
    let now = clock.clone();
    Arc::new(Clipboard::with_clock(settings, move || {
        now.load(Ordering::Relaxed)
    }))
}

#[tear_pbt::test]
fn history_across_replacements() {
    let batch = gens::tuple((
        gens::vec(gens::u8_range(0..=8), 0..=7),
        gens::u32_range(0..=2),
        gens::u32_range(0..=3),
        gens::bool(),
        gens::u8_range(0..=3),
        gens::bool(),
    ));
    property(gens::vec(batch, 1..=5), |cx, batches| {
        let workers = Arc::new(Workers {
            root: tempfile::tempdir_in("/dev/shm")
                .or_else(|_| tempfile::tempdir())
                .unwrap(),
            jobs: Mutex::default(),
        });
        let clock = Arc::new(AtomicI64::new(1_000_000));
        let mut p = plugin(&clock, 30, 0, false);
        let mut registry = Registry::new(vec![p.clone()], workers.clone()).unwrap();
        registry.start();
        workers.drain();
        let dir = registry.host(ID).data_dir();
        let mut private = false;
        let mut ignored = false;
        let mut limit = usize::MAX;
        let mut serial = 0;
        let mut stale = vec![];
        for (actions, age, count, ignore, toggles, advance) in batches {
            let host = registry.host(ID);
            for op in actions {
                let before = p.0.snapshot().clone();
                match op {
                    0..=4 => {
                        serial += 1;
                        let mut clip = if op == 1 || op == 3 {
                            cx.collect("image");
                            view_props::image(1, serial, false)
                        } else {
                            Clip::text(format!("copy {serial}"))
                        };
                        clip.concealed = op == 4;
                        clip.source_app = Some(if op >= 2 { "App" } else { "app" }.into());
                        let skipped = clip.concealed || (ignored && op >= 2);
                        let files = disk(&dir);
                        registry.dispatch(&Event::ClipboardChanged(clip.clone()));
                        workers.drain();
                        let after = p.0.snapshot().clone();
                        if skipped || private {
                            assert!(files == disk(&dir), "filtered/private capture changed disk")
                        }
                        if skipped {
                            cx.collect(if clip.concealed {
                                "concealed"
                            } else {
                                "ignored"
                            });
                            assert!(before.iter().map(|e| &e.id).eq(after.iter().map(|e| &e.id)));
                        } else {
                            if private {
                                cx.collect("private copy")
                            }
                            let active = |e: &&Entry| e.id.starts_with('i') == private;
                            let old = before.iter().filter(active).count();
                            assert_eq!(after.iter().filter(active).count(), (old + 1).min(limit));
                            assert!(
                                before
                                    .iter()
                                    .filter(|e| !active(e))
                                    .map(|e| &e.id)
                                    .eq(after.iter().filter(|e| !active(e)).map(|e| &e.id))
                            );
                            let first = after
                                .iter()
                                .find(|e| e.id.starts_with('i') == private)
                                .unwrap();
                            assert_eq!(first.clip.text, clip.text);
                            if let Some(bytes) = clip.image_png {
                                if private {
                                    assert_eq!(first.clip.image_png.as_ref(), Some(&bytes))
                                } else {
                                    assert_eq!(
                                        fs::read(first.path.as_ref().unwrap()).unwrap(),
                                        bytes.as_ref()
                                    )
                                }
                            }
                        }
                    }
                    5 | 6 => {
                        private = !private;
                        p.perform(Payload("toggle-incognito".into()), &host);
                        workers.drain();
                        assert_eq!(p.0.enabled.load(Ordering::Acquire), private);
                        if !private {
                            assert_eq!(saved(&p).len(), p.0.snapshot().len())
                        }
                    }
                    _ if !before.is_empty() => {
                        cx.collect("delete");
                        let mut view = registry
                            .open(&CommandRef {
                                plugin: ID,
                                command: CommandId("history"),
                            })
                            .unwrap();
                        let payload = if op == 7 {
                            format!("delete:{}", before[0].id)
                        } else {
                            "delete-all".into()
                        };
                        view.perform(Payload(payload.into()), &host);
                        workers.drain();
                        let after = p.0.snapshot().clone();
                        assert_eq!(after.len(), if op == 7 { before.len() - 1 } else { 0 });
                        assert!(after.iter().all(|e| e.id != before[0].id));
                    }
                    _ => {}
                }
            }
            let mut previous = saved(&p);
            // Hold the drainer with work already queued. Replacement cancels
            // captures but must commit the last requested privacy state.
            registry.dispatch(&Event::PanelShown);
            for _ in 0..toggles {
                cx.collect("queued toggle");
                p.perform(Payload("toggle-incognito".into()), &host);
                private = !private;
            }
            registry.dispatch(&Event::ClipboardChanged(Clip::text("cancelled")));
            stale.extend(workers.take());
            if advance {
                clock.fetch_add(86400, Ordering::Relaxed);
            }
            let next = plugin(&clock, age, count, ignore);
            registry.replace(next.clone()).unwrap();
            workers.drain();
            assert!(p.0.snapshot().is_empty());
            p = next;
            ignored = ignore;
            let now = clock.load(Ordering::Relaxed);
            let total = previous.len();
            previous.retain(|(_, _, used)| now - used <= i64::from(age) * 86400);
            if previous.len() < total {
                cx.collect("age prune")
            }
            limit = if count == 0 {
                usize::MAX
            } else {
                count as usize
            };
            if previous.len() > limit {
                cx.collect("count prune")
            }
            if count > 0 {
                previous.truncate(count as usize)
            } else {
                cx.collect("unlimited")
            }
            assert_eq!(saved(&p), previous, "startup retention");
            let images = p.0.snapshot().iter().filter(|e| e.path.is_some()).count();
            assert_eq!(fs::read_dir(dir.join("images")).unwrap().count(), images);
            assert_eq!(p.0.snapshot().len(), previous.len());
            assert_eq!(
                p.0.enabled.load(Ordering::Acquire),
                private,
                "requested mode"
            );
        }
        let files = disk(&dir);
        for job in stale.into_iter().rev() {
            job();
            assert!(files == disk(&dir), "retired worker wrote to disk")
        }
        let previous = saved(&p);
        drop(registry);
        drop(p);
        let restart = plugin(&clock, 30, 0, false);
        registry = Registry::new(vec![restart.clone()], workers.clone()).unwrap();
        registry.start();
        workers.drain();
        assert_eq!(saved(&restart), previous, "restart");
        assert_eq!(restart.0.enabled.load(Ordering::Acquire), private);
    })
    .check();
}
