use sigil_core::*;
use std::{fs, thread};
use tear_pbt::prelude::*;
mod support;
use support::tempdir;

const HALF: u64 = 3 * 86400;

#[tear_pbt::test(runs = 40)]
fn usage_history() {
    let step = gens::tuple((
        gens::constant_from(["a", "b"]),
        gens::constant_from(["", "x", "command/y", "é/\n"]),
        gens::usize_range(0..=8),
    ));
    property(gens::vec(step, 1..=20), |cx, steps| {
        let scratch = tempdir().unwrap();
        let path = scratch.path().join("history");
        let mut f = Frecency::load(&path);
        let mut catalog = vec![];
        let mut events = vec![];
        for (plugin, key, tick) in steps {
            let id = ItemRef {
                plugin: PluginId(plugin),
                key: key.into(),
            };
            let now = tick as u64 * HALF / 2;
            let mut before = f.snapshot(now);
            let count = events.iter().filter(|x| **x == id).count() + 1;
            if count > 1 {
                cx.collect("repeat");
            }
            events.push(id.clone());
            f.record(&id, now);
            before.insert(id.clone(), count as f64);
            assert_eq!(f.snapshot(now), before, "only recorded item changes");
            assert_eq!(f.snapshot(0)[&id], count as f64, "clock rollback");
            assert_eq!(f.snapshot(now + HALF)[&id], count as f64 / 2., "half life");
            assert!(
                (f.snapshot(now + HALF / 2)[&id] * 2f64.sqrt() - count as f64).abs() < 1e-12,
                "fractional decay"
            );
            assert_eq!(f.snapshot(u64::MAX)[&id], 0., "extreme age");
            catalog.push((
                id.plugin,
                vec![Item::new(key, key, Action::new("go", Effect::Close))],
            ));
            let hits = search(
                &CatalogSnapshot::default(),
                catalog.clone(),
                &Query::new(""),
                &before,
                usize::MAX,
            );
            assert_eq!(hits.len(), before.len(), "recent set");
            assert!(
                hits.windows(2)
                    .all(|w| before[&w[0].item] >= before[&w[1].item]),
                "recent order"
            );
        }
        assert!(!path.exists(), "memory only");
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn pending_save_precedence() {
    property(
        (
            gens::vec(gens::usize_range(0..=5), 2..=8),
            gens::constant_from(["", "{", "[]", "null", "{\"bad\":{}}"]),
        ),
        |cx, (order, corrupt)| {
            let scratch = tempdir().unwrap();
            let path = scratch.path().join("history");
            fs::write(&path, corrupt).unwrap();
            let mut f = Frecency::load(&path);
            assert!(f.snapshot(0).is_empty(), "recover");
            let mut saves = vec![];
            for i in 0..order.len() {
                f.record(
                    &ItemRef {
                        plugin: PluginId("p"),
                        key: if i % 2 == 0 { "command/x" } else { "é/\n" }.into(),
                    },
                    i as u64,
                );
                saves.push((f.pending_save().unwrap(), f.snapshot(HALF)));
            }
            drop(f);
            assert_eq!(fs::read(&path).unwrap(), corrupt.as_bytes(), "deferred");
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            assert!(
                saves.last().unwrap().0.clone().write().is_err(),
                "failed newest"
            );
            fs::remove_dir(&path).unwrap();
            let mut latest = 0;
            for index in order {
                let i = index % saves.len();
                if i < latest {
                    cx.collect("stale worker");
                }
                latest = latest.max(i);
                saves[i].0.clone().write().unwrap();
                assert_eq!(
                    Frecency::load(&path).snapshot(HALF),
                    saves[latest].1,
                    "highest successful"
                );
            }
            thread::scope(|scope| {
                for (save, _) in saves.clone() {
                    scope.spawn(move || save.write().unwrap());
                }
            });
            assert_eq!(
                Frecency::load(&path).snapshot(HALF),
                saves.last().unwrap().1,
                "parallel saves"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn persisted_counts_saturate() {
    property(gens::usize_range(0..=4), |cx, gap| {
        cx.collect(if gap == 0 { "max" } else { "near max" });
        let scratch = tempdir().unwrap();
        let path = scratch.path().join("history");
        let id = ItemRef {
            plugin: PluginId("p"),
            key: "x".into(),
        };
        let seed = serde_json::json!({"p/x":{"count":u64::MAX-gap as u64,"last_used_unix_secs":0}});
        fs::write(&path, seed.to_string()).unwrap();
        let mut f = Frecency::load(&path);
        for _ in 0..=gap {
            f.record(&id, u64::MAX);
        }
        f.pending_save().unwrap().write().unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["p/x"]["count"], u64::MAX, "saturated");
        assert_eq!(
            saved["p/x"]["last_used_unix_secs"],
            u64::MAX,
            "updated time"
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
