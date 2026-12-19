use super::*;
use tear_pbt::prelude::*;

#[path = "../../clipboard/src/test_support.rs"]
mod test_support;
use test_support::ReloadWorkers;

use sigil_core::{PluginId, Registry};
const ID: PluginId = PluginId("emoji");
const THUMBS: [&str; 6] = ["👍", "👍🏻", "👍🏼", "👍🏽", "👍🏾", "👍🏿"];

fn plugin(tone: usize) -> Arc<Emoji> {
    let skin_tone = [
        SkinTone::Default,
        SkinTone::Light,
        SkinTone::MediumLight,
        SkinTone::Medium,
        SkinTone::MediumDark,
        SkinTone::Dark,
    ][tone];
    Arc::new(Emoji::new(Settings { skin_tone }))
}
fn recent(p: &Emoji) -> Recent {
    p.history.state.lock().unwrap().recent.clone()
}

// The alphabet fits in Recent. Before startup runs, the live prefix
// contains just new picks. The untouched disk suffix must survive.
fn check_save(prefix: Recent, before: &[String], after: &[String], tone: usize) {
    assert!(after.len() >= prefix.len());
    assert_eq!(&after[..prefix.len()], prefix, "pending picks");
    let untouched = before
        .iter()
        .map(|s| {
            if THUMBS.contains(&s.as_str()) {
                THUMBS[tone]
            } else {
                s.as_str()
            }
        })
        .filter(|s| !prefix.contains(s))
        .collect::<Vec<_>>();
    assert_eq!(&after[prefix.len()..], untouched, "previous picks");
}

#[tear_pbt::test]
fn queued_picks_survive_tone_changes() {
    let batch = gens::tuple((
        gens::vec(gens::usize_range(0..=5), 0..=7),
        gens::usize_range(0..=5),
    ));
    property(gens::vec(batch, 1..=5), |cx, batches| {
        let workers = Arc::new(ReloadWorkers::new());
        let mut tone = 0;
        let mut p = plugin(tone);
        let registry = Registry::new(vec![p.clone()], workers.clone()).unwrap();
        registry.start();
        let path = registry.host(ID).data_dir().join("recent.json");
        fs::write(&path, r#"["🍎","👍"]"#).unwrap();
        let disk = || serde_json::from_slice::<Vec<String>>(&fs::read(&path).unwrap()).unwrap();
        let mut stale = vec![];
        for (actions, next) in batches {
            let mut dirty = false;
            for op in actions {
                let before = recent(&p);
                if op >= 4 {
                    cx.collect("worker");
                    let persisted = disk();
                    workers.drain_reverse();
                    let saved = disk();
                    if dirty {
                        check_save(before, &persisted, &saved, tone)
                    } else {
                        assert_eq!(saved, persisted)
                    }
                    dirty = false;
                } else {
                    if !*p.history.loaded.lock().unwrap() {
                        cx.collect("pick before load")
                    }
                    let key = [THUMBS[tone], "🔥", "🍎", "😂"][op];
                    let verb = if op.is_multiple_of(2) {
                        "paste"
                    } else {
                        "copy"
                    };
                    p.perform(Payload(format!("{verb}:{key}").into()), &registry.host(ID));
                    let after = recent(&p);
                    assert_eq!(after.first(), Some(&key));
                    assert_eq!(
                        after[1..],
                        before.into_iter().filter(|k| *k != key).collect::<Vec<_>>()
                    );
                    dirty = true;
                }
            }
            let prefix = recent(&p);
            let persisted = disk();
            stale.extend(workers.take());
            let new = plugin(next);
            registry.replace(new.clone()).unwrap();
            let saved = disk();
            if dirty {
                cx.collect("flush on stop");
                check_save(prefix, &persisted, &saved, tone);
            } else {
                assert_eq!(saved, persisted)
            }
            if tone != next {
                cx.collect("tone change")
            }
            tone = next;
            assert_eq!(
                new.suggest(&Query::new(":thumbsup"))[0].key.as_str(),
                THUMBS[tone]
            );
            p = new;
        }
        workers.drain_reverse();
        let saved = disk();
        check_save(
            vec![],
            &saved,
            &recent(&p).into_iter().map(String::from).collect::<Vec<_>>(),
            tone,
        );
        // Hold the file open to detect atomic rewrites of identical bytes.
        #[cfg(unix)]
        let original = fs::File::open(&path).unwrap();
        for job in stale.into_iter().rev() {
            job();
            assert_eq!(disk(), saved, "retired worker");
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(
                    original.metadata().unwrap().ino(),
                    fs::metadata(&path).unwrap().ino()
                );
            }
        }
    })
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
