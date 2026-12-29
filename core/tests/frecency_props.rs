use sigil_core::*;
use std::{fs, thread};
use tear_pbt::prelude::*;
mod support;
use support::tempdir;

const HALF: u64 = GLOBAL_HALF_LIFE_SECS as u64;
const AFFINITY_HALF: u64 = AFFINITY_HALF_LIFE_SECS as u64;

fn item(plugin: &str, key: &str) -> ItemRef {
    ItemRef {
        plugin: PluginId(match plugin {
            "a" => "a",
            "b" => "b",
            _ => "p",
        }),
        key: key.into(),
    }
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
}

#[tear_pbt::test(runs = 40)]
fn usage_history() {
    let step = gens::tuple((
        gens::constant_from(["a", "b"]),
        gens::constant_from(["x", "y", "command/y", "é/\n"]),
        gens::constant_from([0, HALF / 4, HALF / 2, HALF, 2 * HALF, 5 * HALF]),
    ));
    property(gens::vec(step, 1..=20), |cx, steps| {
        let scratch = tempdir().unwrap();
        let path = scratch.path().join("history");
        let mut f = Frecency::load(&path);
        let mut unique: Vec<ItemRef> = vec![];
        let mut now: u64 = 0;
        for (plugin, key, advance) in steps {
            let id = item(plugin, key);
            now = now.saturating_add(advance);
            let before = f.snapshot(now);
            cx.collect(if before.contains_usage(&id) {
                "repeat"
            } else {
                "fresh"
            });
            f.record(&id, None, now);
            let after = f.snapshot(now);
            assert!(
                approx(after.usage(&id), before.usage(&id) + 1.0),
                "decay before increment at {now}"
            );
            for other in &unique {
                if *other != id {
                    assert_eq!(
                        after.usage(other),
                        before.usage(other),
                        "only recorded item changes"
                    );
                }
            }
            assert_eq!(
                f.snapshot(0).usage(&id),
                after.usage(&id),
                "clock rollback evaluates age as zero"
            );
            assert!(
                approx(f.snapshot(now + HALF).usage(&id), after.usage(&id) / 2.0),
                "10-day half life"
            );
            let extreme = f.snapshot(u64::MAX);
            assert!(extreme.is_empty(), "extreme age empties snapshot");
            assert_eq!(extreme.usage(&id), 0.0, "extreme age is zero");
            if !unique.contains(&id) {
                unique.push(id.clone());
            }
        }
        let victim = unique[0].clone();
        let later = now.saturating_add(30 * HALF);
        let stale = f.snapshot(later).usage(&victim);
        f.record(&victim, None, later);
        let revived = f.snapshot(later).usage(&victim);
        assert!(
            (1.0..1.001).contains(&revived) && approx(revived, stale + 1.0),
            "no count resurrection: stale {stale} revived {revived}"
        );
        assert!(!path.exists(), "memory only until pending_save");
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
            gens::constant_from([
                "",
                "{",
                "{\"bad\":{}}",
                "{\"version\":99,\"usage\":{},\"affinity\":{}}",
                "{\"version\":99,\"usage\":{\"p/x\":{\"score\":5.0,\"at_unix_secs\":0}},\"affinity\":{}}",
                "{\"version\":1,\"usage\":{\"p/x\":{\"score\":5.0,\"at_unix_secs\":0}},\"affinity\":{}}",
            ]),
        ),
        |cx, (order, corrupt)| {
            let scratch = tempdir().unwrap();
            let path = scratch.path().join("history");
            fs::write(&path, corrupt).unwrap();
            let mut f = Frecency::load(&path);
            assert!(f.snapshot(0).is_empty(), "corrupt or unknown version recovers");
            let mut saves = vec![];
            for i in 0..order.len() {
                let q = Query::new("cal");
                f.record(
                    &item("p", if i % 2 == 0 { "command/x" } else { "é/\n" }),
                    Some(&q),
                    i as u64,
                );
                saves.push((f.pending_save().unwrap(), f.snapshot(HALF)));
            }
            drop(f);
            assert_eq!(fs::read(&path).unwrap(), corrupt.as_bytes(), "deferred write");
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
                    "highest sequence wins"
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
                "parallel saves keep highest sequence"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn v1_migration_and_decayed_bumps() {
    property(
        gens::tuple((
            gens::constant_from([0u64, 1, 2, 7, 100, u64::MAX, u64::MAX - 1, u64::MAX - 3]),
            gens::constant_from([0u64, 1000, HALF]),
            gens::usize_range(0..=3usize),
        )),
        |cx, (count, last_used, bumps)| {
            cx.collect(if count > u64::MAX - 4 {
                "near max"
            } else {
                "ordinary"
            });
            let scratch = tempdir().unwrap();
            let path = scratch.path().join("history");
            let x = item("p", "x");
            let seed = serde_json::json!({
                "p/x": {"count": count, "last_used_unix_secs": last_used},
                "p/y": {"count": 0, "last_used_unix_secs": 500},
            });
            fs::write(&path, seed.to_string()).unwrap();
            let mut f = Frecency::load(&path);
            let snap = f.snapshot(last_used);
            if count > 0 {
                assert!(approx(snap.usage(&x), count as f64), "v1 count preserved");
            } else {
                assert!(!snap.contains_usage(&x), "zero count dropped");
            }
            assert!(!snap.contains_usage(&item("p", "y")), "zero entry dropped");
            assert!(
                snap.query_affinities(&Query::new("cal")).is_empty(),
                "v1 no affinity"
            );
            for _ in 0..=bumps {
                f.record(&x, None, u64::MAX);
            }
            assert!(
                approx(f.snapshot(u64::MAX).usage(&x), (bumps + 1) as f64),
                "decayed bumps at MAX"
            );
            f.pending_save().unwrap().write().unwrap();
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved["version"], 2, "saved as v2");
            assert_eq!(
                saved["usage"].as_object().map(|m| m.len()),
                Some(1),
                "only bumped entry persists"
            );
            assert!(
                approx(
                    saved["usage"]["p/x"]["score"].as_f64().unwrap_or(f64::NAN),
                    (bumps + 1) as f64
                ),
                "v2 score"
            );
            assert_eq!(
                saved["usage"]["p/x"]["at_unix_secs"],
                u64::MAX,
                "updated time"
            );
            assert_eq!(
                saved["affinity"].as_object().map(|m| m.len()),
                Some(0),
                "empty affinity"
            );
            assert_eq!(
                Frecency::load(&path).snapshot(u64::MAX),
                f.snapshot(u64::MAX),
                "v2 round trip"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn v2_affinity_normalization_and_case_merge() {
    property(
        gens::tuple((
            gens::usize_range(1..=10),
            gens::usize_range(1..=10),
            gens::usize_range(1..=10),
        )),
        |_, (a, b, c)| {
            let scratch = tempdir().unwrap();
            let path = scratch.path().join("history");
            let long33 = "z".repeat(33);
            let seed = serde_json::json!({
                "version": 2,
                "usage": {
                    "p/bad": {"score": -1.0, "at_unix_secs": 1000},
                    "p/zero": {"score": 0.0, "at_unix_secs": 1000},
                },
                "affinity": {
                    "CAL": {"p/x": {"score": a, "at_unix_secs": 1000}},
                    " cal ": {"p/x": {"score": b, "at_unix_secs": 1000}},
                    "Cal": {"p/x": {"score": c, "at_unix_secs": 1000}, "p/w": {"score": 42.0, "at_unix_secs": 1000}},
                    "x": {"p/x": {"score": 7.0, "at_unix_secs": 1000}},
                    long33.clone(): {"p/x": {"score": 7.0, "at_unix_secs": 1000}},
                }
            });
            fs::write(&path, seed.to_string()).unwrap();
            let f = Frecency::load(&path);
            let snap = f.snapshot(1000);
            let expected = (a.max(b).max(c) as f64).min(AFFINITY_SCORE_CAP);
            assert!(
                approx(snap.affinity(&Query::new("cal"), &item("p", "x")), expected),
                "case-colliding keys merge to higher entry"
            );
            assert_eq!(snap.affinity(&Query::new("x"), &item("p", "x")), 0.0, "1-char dropped");
            assert_eq!(
                snap.affinity(&Query::new(&long33), &item("p", "x")),
                0.0,
                "33-char dropped"
            );
            assert!(
                approx(
                    snap.affinity(&Query::new("cal"), &item("p", "w")),
                    AFFINITY_SCORE_CAP
                ),
                "affinity score clamped to cap"
            );
            assert_eq!(snap.usage(&item("p", "bad")), 0.0, "negative usage dropped");
            assert!(!snap.contains_usage(&item("p", "zero")), "zero usage dropped");
            f.pending_save().unwrap().write().unwrap();
            assert_eq!(
                Frecency::load(&path).snapshot(1000),
                snap,
                "normalized v2 round trip"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 20)]
fn pending_save_eviction_keeps_highest_ranked() {
    property(
        gens::tuple((gens::usize_range(1..=6), gens::usize_range(1..=6))),
        |_, (extra_usage, extra_affinity)| {
            let scratch = tempdir().unwrap();
            let path = scratch.path().join("history");
            let fill = |prefix: &str, n: usize| {
                (0..n)
                    .map(|i| {
                        (
                            format!("p/{prefix}{i}"),
                            serde_json::json!({"score": (i + 1) as f64, "at_unix_secs": 0}),
                        )
                    })
                    .collect::<serde_json::Map<String, serde_json::Value>>()
            };
            let seed = serde_json::json!({
                "version": 2,
                "usage": fill("u", MAX_USAGE_ENTRIES + extra_usage),
                "affinity": {"qq": fill("a", MAX_AFFINITY_ENTRIES + extra_affinity)},
            });
            fs::write(&path, seed.to_string()).unwrap();
            let mut f = Frecency::load(&path);
            let live = f.snapshot(0);
            assert_eq!(live.usage_len(), MAX_USAGE_ENTRIES, "usage bounded at load");
            assert_eq!(
                live.query_affinities(&Query::new("qq")).len(),
                MAX_AFFINITY_ENTRIES,
                "affinity bounded at load"
            );
            let fresh = item("p", "new");
            f.record(&fresh, None, 0);
            let live = f.snapshot(0);
            assert_eq!(
                live.usage_len(),
                MAX_USAGE_ENTRIES,
                "usage bounded after record"
            );
            assert!(
                !live.contains_usage(&fresh),
                "new lowest usage evicted live"
            );
            assert_eq!(
                live.query_affinities(&Query::new("qq")).len(),
                MAX_AFFINITY_ENTRIES,
                "affinity bounded after None record"
            );
            f.pending_save().unwrap().write().unwrap();
            assert_eq!(
                Frecency::load(&path).snapshot(0),
                live,
                "in-session survivors equal reload survivors"
            );
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let usage = saved["usage"].as_object().expect("usage object");
            assert_eq!(usage.len(), MAX_USAGE_ENTRIES, "usage cap");
            assert!(
                !usage.contains_key(&format!("p/u{}", extra_usage - 1)),
                "lowest usage evicted"
            );
            assert!(
                usage.contains_key(&format!("p/u{}", extra_usage)),
                "boundary usage kept"
            );
            let affinity = saved["affinity"]["qq"]
                .as_object()
                .expect("affinity object");
            assert_eq!(affinity.len(), MAX_AFFINITY_ENTRIES, "affinity cap");
            assert!(
                !affinity.contains_key(&format!("p/a{}", extra_affinity - 1)),
                "lowest affinity evicted"
            );
            assert!(
                affinity.contains_key(&format!("p/a{}", extra_affinity)),
                "boundary affinity kept"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn query_affinity_dynamics() {
    let action = gens::tuple((
        gens::constant_from(["a1", "a2", "a3"]),
        gens::usize_range(0..=7usize),
        gens::constant_from([0u64, 3600, 86_400, AFFINITY_HALF]),
    ));
    property(
        gens::tuple((gens::usize_range(8..=60usize), gens::vec(action, 0..=16))),
        |_, (veteran_picks, actions)| {
            let a = item("p", "a1");
            let b = item("p", "a2");
            let scratch = tempdir().unwrap();
            let fresh = |name: &str| Frecency::load(scratch.path().join(name));

            let probes: Vec<String> = vec![
                String::new(),
                "a".into(),
                "ab".into(),
                " ab ".into(),
                "aé".into(),
                "a".repeat(32),
                "a".repeat(33),
                "é".repeat(32),
                "é".repeat(33),
                "CAL".into(),
            ];
            for probe in &probes {
                let mut f = fresh("gate");
                let q = Query::new(probe);
                f.record(&a, Some(&q), 1000);
                let snap = f.snapshot(1000);
                let chars = probe.trim().to_lowercase().chars().count();
                assert!(approx(snap.usage(&a), 1.0), "global usage always records");
                let valid = (2..=32).contains(&chars);
                assert!(
                    approx(snap.affinity(&q, &a), f64::from(valid)),
                    "affinity gating for {probe:?} ({chars} chars)"
                );
                if !valid {
                    assert!(snap.query_affinities(&q).is_empty(), "ignored {probe:?}");
                }
            }

            let mut f = fresh("cap");
            let cal = Query::new("cal");
            for _ in 0..veteran_picks {
                f.record(&a, Some(&cal), 10_000);
            }
            assert!(
                approx(f.snapshot(10_000).affinity(&cal, &a), AFFINITY_SCORE_CAP),
                "cap 8.0"
            );
            assert!(
                f.snapshot(10_000).is_latched(&cal, &a),
                "capped veteran latched"
            );
            assert!(
                approx(f.snapshot(10_000 + AFFINITY_HALF).affinity(&cal, &a), 4.0),
                "30-day half life"
            );
            let eighth = f.snapshot(10_000 + 3 * AFFINITY_HALF);
            assert!(approx(eighth.affinity(&cal, &a), 1.0), "three half lives");
            assert!(!eighth.is_latched(&cal, &a), "below latch threshold");

            let mut f = fresh("flip");
            for _ in 0..veteran_picks {
                f.record(&a, Some(&cal), 5000);
            }
            let inhibit = (-1.5f64).exp2();
            f.record(&b, Some(&cal), 5000);
            let after_one = f.snapshot(5000);
            assert!(
                approx(after_one.affinity(&cal, &a), AFFINITY_SCORE_CAP * inhibit),
                "misclick contrastive decay"
            );
            assert!(
                approx(after_one.affinity(&cal, &b), 1.0),
                "misclick credited"
            );
            assert!(
                after_one.affinity(&cal, &a) > after_one.affinity(&cal, &b),
                "veteran survives one misclick"
            );
            assert!(after_one.is_latched(&cal, &a), "veteran still latched");
            f.record(&b, Some(&cal), 5000);
            let after_two = f.snapshot(5000);
            assert!(
                approx(
                    after_two.affinity(&cal, &a),
                    AFFINITY_SCORE_CAP * inhibit * inhibit
                ),
                "second pick decays veteran again"
            );
            assert!(
                approx(after_two.affinity(&cal, &b), 2.0),
                "second pick credited"
            );
            assert!(
                after_two.affinity(&cal, &b) > after_two.affinity(&cal, &a),
                "challenger flips habit on second pick"
            );
            assert!(!after_two.is_latched(&cal, &a), "veteran unlatched");
            assert!(after_two.is_latched(&cal, &b), "challenger latched");

            let mut f = fresh("scope");
            let ca = Query::new("ca");
            let calendar = Query::new("calendar");
            for _ in 0..4 {
                f.record(&a, Some(&ca), 7000);
            }
            for _ in 0..8 {
                f.record(&a, Some(&calendar), 7000);
            }
            f.record(&b, Some(&cal), 7000);
            let scoped = f.snapshot(7000);
            assert!(
                approx(scoped.affinity(&ca, &a), 4.0),
                "shorter prefix untouched"
            );
            assert!(
                approx(scoped.affinity(&calendar, &a), AFFINITY_SCORE_CAP * inhibit),
                "longer stored query inhibited"
            );
            f.record(&b, Some(&ca), 7000);
            let scoped2 = f.snapshot(7000);
            assert!(
                approx(scoped2.affinity(&ca, &a), 4.0 * inhibit),
                "equal stored query inhibited"
            );

            let mut f = fresh("prefix");
            for _ in 0..6 {
                f.record(&a, Some(&calendar), 9000);
            }
            let snap = f.snapshot(9000);
            let exact = snap.affinity(&calendar, &a);
            assert!(approx(exact, 6.0), "exact stored score");
            assert_eq!(
                snap.affinity(&ca, &a),
                0.0,
                "no prefix credit below 3 chars"
            );
            assert!(
                approx(snap.affinity(&cal, &a), exact * 0.5 * (-5f64).exp2()),
                "attenuated prefix credit cal"
            );
            let calx = Query::new("calx");
            for _ in 0..8 {
                f.record(&a, Some(&calx), 9000);
            }
            assert!(
                approx(
                    f.snapshot(9000).affinity(&cal, &a),
                    AFFINITY_SCORE_CAP * 0.5 * 0.5
                ),
                "prefix credit keeps per-item maximum"
            );
            assert!(
                f.snapshot(9000).is_latched(&cal, &a),
                "prefix credit can latch"
            );
            let cafex = Query::new("caféx");
            for _ in 0..8 {
                f.record(&a, Some(&cafex), 9000);
            }
            let snap3 = f.snapshot(9000);
            assert!(
                approx(
                    snap3.affinity(&Query::new("caf"), &a),
                    AFFINITY_SCORE_CAP * 0.5 * 0.25
                ),
                "multibyte prefix credit counts chars not bytes"
            );
            assert_eq!(
                snap3.affinity(&ca, &a),
                0.0,
                "no multibyte credit below 3 chars"
            );

            let choices: Vec<String> = vec![
                "c".into(),
                "ca".into(),
                "cal".into(),
                "call".into(),
                "calendar".into(),
                "sl".into(),
                "s".into(),
                "z".repeat(33),
            ];
            let items = [item("p", "a1"), item("p", "a2"), item("p", "a3")];
            let mut f = fresh("seq");
            let mut t: u64 = 20_000;
            for (key, pick, advance) in actions {
                t = t.saturating_add(advance);
                let chosen = item("p", key);
                let q = Query::new(&choices[pick]);
                let valid = (2..=32).contains(&q.as_str().trim().to_lowercase().chars().count());
                let before = f.snapshot(t);
                f.record(&chosen, Some(&q), t);
                let after = f.snapshot(t);
                for probe in ["ca", "cal", "calendar", "sl"] {
                    let pq = Query::new(probe);
                    for cand in &items {
                        let value = after.affinity(&pq, cand);
                        assert!(
                            value.is_finite() && (0.0..=AFFINITY_SCORE_CAP + 1e-9).contains(&value),
                            "affinity bounded"
                        );
                        if !valid {
                            assert!(
                                approx(value, before.affinity(&pq, cand)),
                                "ignored query leaves affinity unchanged"
                            );
                        }
                    }
                }
                if valid {
                    assert!(
                        after.affinity(&q, &chosen) + 1e-9 >= before.affinity(&q, &chosen),
                        "reinforcement never lowers chosen affinity"
                    );
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn from_usage_drops_invalid_and_nonpositive() {
    let good = item("p", "good");
    let snap = FrecencySnapshot::from_usage([
        (good.clone(), 2.0),
        (item("p", "zero"), 0.0),
        (item("p", "neg"), -1.0),
        (item("p", "nan"), f64::NAN),
        (item("p", "inf"), f64::INFINITY),
        (item("p", "ninf"), f64::NEG_INFINITY),
    ]);
    assert_eq!(snap.usage(&good), 2.0, "valid entry kept");
    assert_eq!(snap.usage_len(), 1, "only finite positive entries kept");
    for key in ["zero", "neg", "nan", "inf", "ninf"] {
        assert!(!snap.contains_usage(&item("p", key)), "dropped {key}");
        assert_eq!(snap.usage(&item("p", key)), 0.0, "dropped {key} reads zero");
    }
    let bad_only: FrecencySnapshot = [(item("p", "x"), f64::NAN), (item("p", "y"), 0.0)]
        .into_iter()
        .collect();
    assert!(bad_only.is_empty(), "all-invalid snapshot is empty");
}

#[test]
fn eviction_ties_keep_lowest_keys_deterministically() {
    let scratch = tempdir().unwrap();
    let path = scratch.path().join("history");
    let mut usage = serde_json::Map::new();
    for i in 0..700 {
        usage.insert(
            format!("a/u{i:04}"),
            serde_json::json!({"score": 1.0, "at_unix_secs": 7}),
        );
        usage.insert(
            format!("b/u{i:04}"),
            serde_json::json!({"score": 1.0, "at_unix_secs": 7}),
        );
    }
    let mut qa = serde_json::Map::new();
    let mut qb = serde_json::Map::new();
    for i in 0..1500 {
        qa.insert(
            format!("p/a{i:04}"),
            serde_json::json!({"score": 1.0, "at_unix_secs": 7}),
        );
    }
    for i in 0..1000 {
        qb.insert(
            format!("p/b{i:04}"),
            serde_json::json!({"score": 1.0, "at_unix_secs": 7}),
        );
    }
    let seed = serde_json::json!({"version": 2, "usage": usage, "affinity": {"qa": qa, "qb": qb}});
    fs::write(&path, seed.to_string()).unwrap();
    Frecency::load(&path)
        .pending_save()
        .unwrap()
        .write()
        .unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let usage = saved["usage"].as_object().unwrap();
    assert_eq!(usage.len(), MAX_USAGE_ENTRIES, "usage tie cap");
    assert!(usage.contains_key("a/u0699"), "plugin a wins ties");
    assert!(usage.contains_key("b/u0323"), "324th b entry survives");
    assert!(!usage.contains_key("b/u0324"), "325th b entry evicted");
    assert!(!usage.contains_key("b/u0699"), "last b entry evicted");
    let affinity = &saved["affinity"];
    assert_eq!(
        affinity["qa"].as_object().unwrap().len(),
        1500,
        "query qa wins ties"
    );
    assert_eq!(
        affinity["qb"].as_object().unwrap().len(),
        MAX_AFFINITY_ENTRIES - 1500,
        "qb remainder"
    );
    assert!(
        affinity["qb"].as_object().unwrap().contains_key("p/b0547"),
        "boundary qb kept"
    );
    assert!(
        !affinity["qb"].as_object().unwrap().contains_key("p/b0548"),
        "qb eviction boundary"
    );
}

#[test]
fn live_caps_bound_on_record_including_none() {
    let scratch = tempdir().unwrap();
    let path = scratch.path().join("history");
    let mut f = Frecency::load(&path);
    for i in 0..1030 {
        f.record(&item("p", &format!("u{i:04}")), None, 1000);
    }
    let snap = f.snapshot(1000);
    assert_eq!(snap.usage_len(), MAX_USAGE_ENTRIES, "live usage cap");
    assert!(
        snap.contains_usage(&item("p", "u0000")),
        "lowest key survives"
    );
    assert!(
        !snap.contains_usage(&item("p", "u1024")),
        "1025th key evicted live"
    );
    assert!(
        !snap.contains_usage(&item("p", "u1029")),
        "last key evicted live"
    );
    let a = item("p", "a1");
    for i in 0..2050 {
        let q = Query::new(&format!("q{i:04}"));
        f.record(&a, Some(&q), 1000);
    }
    let snap = f.snapshot(1000);
    let total: usize = (0..2050)
        .map(|i| {
            snap.query_affinities(&Query::new(&format!("q{i:04}")))
                .len()
        })
        .sum();
    assert_eq!(total, MAX_AFFINITY_ENTRIES, "live affinity cap");
    assert!(
        approx(snap.affinity(&Query::new("q0000"), &a), 1.0),
        "lowest query survives"
    );
    assert!(
        approx(snap.affinity(&Query::new("q2047"), &a), 1.0),
        "boundary query survives"
    );
    assert_eq!(
        snap.affinity(&Query::new("q2048"), &a),
        0.0,
        "2049th query evicted live"
    );
    f.record(&item("p", "after"), None, 1000);
    let snap = f.snapshot(1000);
    assert_eq!(
        (0..2050)
            .map(|i| snap
                .query_affinities(&Query::new(&format!("q{i:04}")))
                .len())
            .sum::<usize>(),
        MAX_AFFINITY_ENTRIES,
        "affinity cap after None record"
    );
    assert!(
        snap.contains_usage(&item("p", "after")),
        "None record still records usage"
    );
    f.pending_save().unwrap().write().unwrap();
    assert_eq!(
        Frecency::load(&path).snapshot(1000),
        snap,
        "live survivors equal reload survivors"
    );
}

#[cfg(unix)]
#[test]
fn history_file_is_private_0600_including_replacement() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempdir().unwrap();
    let path = scratch.path().join("history");
    let mode_of = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    fs::write(&path, "seed").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let mut f = Frecency::load(&path);
    f.record(&item("p", "x"), None, 1000);
    f.pending_save().unwrap().write().unwrap();
    assert_eq!(mode_of(&path), 0o600, "private mode on first save");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    f.record(&item("p", "y"), None, 1001);
    f.pending_save().unwrap().write().unwrap();
    assert_eq!(mode_of(&path), 0o600, "private mode after replacement");
    assert_eq!(
        Frecency::load(&path).snapshot(1001).usage(&item("p", "y")),
        1.0,
        "replacement persisted"
    );
}
