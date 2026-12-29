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

#[test]
fn affinity_query_boundaries_count_trimmed_characters() {
    let dir = tempdir().unwrap();
    let a = item("p", "a1");
    for (text, valid) in [
        ("", false),
        ("a", false),
        ("ab", true),
        (" ab ", true),
        ("aé", true),
        (&"a".repeat(32), true),
        (&"a".repeat(33), false),
        (&"é".repeat(32), true),
        (&"é".repeat(33), false),
        ("CAL", true),
    ] {
        let mut f = Frecency::load(dir.path().join("gate"));
        let q = Query::new(text);
        f.record(&a, Some(&q), 1000);
        let snap = f.snapshot(1000);
        assert_eq!(snap.usage(&a), 1.0);
        assert_eq!(snap.affinity(&q, &a), f64::from(valid), "{text:?}");
        assert_eq!(snap.query_affinities(&q).is_empty(), !valid);
    }
}

fn pick(f: &mut Frecency, target: &ItemRef, query: &Query, times: usize) {
    for _ in 0..times {
        f.record(target, Some(query), 1000);
    }
}

#[test]
fn prefix_credit_and_inhibition() {
    let dir = tempdir().unwrap();
    let a = item("p", "a1");
    let b = item("p", "a2");
    let [ca, cal, calendar] = ["ca", "cal", "calendar"].map(Query::new);
    let mut f = Frecency::load(dir.path().join("scope"));
    pick(&mut f, &a, &ca, 4);
    pick(&mut f, &a, &calendar, 8);
    pick(&mut f, &b, &cal, 1);
    let snap = f.snapshot(1000);
    assert_eq!(snap.affinity(&ca, &a), 4.0, "shorter query unchanged");
    assert!(approx(
        snap.affinity(&calendar, &a),
        8.0 * (-1.5_f64).exp2()
    ));
    pick(&mut f, &b, &ca, 1);
    assert!(approx(
        f.snapshot(1000).affinity(&ca, &a),
        4.0 * (-1.5_f64).exp2()
    ));

    let mut f = Frecency::load(dir.path().join("prefix"));
    pick(&mut f, &a, &calendar, 6);
    let snap = f.snapshot(1000);
    assert_eq!(snap.affinity(&calendar, &a), 6.0);
    assert_eq!(snap.affinity(&ca, &a), 0.0);
    assert_eq!(snap.affinity(&cal, &a), 6.0 / 64.0);
    pick(&mut f, &a, &Query::new("calx"), 8);
    let snap = f.snapshot(1000);
    assert_eq!(snap.affinity(&cal, &a), 2.0, "take maximum, not sum");
    assert!(snap.is_latched(&cal, &a));
    pick(&mut f, &a, &Query::new("caféx"), 8);
    let snap = f.snapshot(1000);
    assert_eq!(
        snap.affinity(&Query::new("caf"), &a),
        1.0,
        "count chars, not bytes"
    );
    assert_eq!(snap.affinity(&ca, &a), 0.0);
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
            let scratch = tempdir().unwrap();
            let mut f = Frecency::load(scratch.path().join("habit"));
            let a = item("p", "a1");
            let b = item("p", "a2");
            let cal = Query::new("cal");
            pick(&mut f, &a, &cal, veteran_picks);
            for (halves, expected, latched) in [(0, 8.0, true), (1, 4.0, true), (3, 1.0, false)] {
                let snap = f.snapshot(1000 + halves * AFFINITY_HALF);
                assert!(approx(snap.affinity(&cal, &a), expected));
                assert_eq!(snap.is_latched(&cal, &a), latched);
            }
            // The first pick is a misclick; the second changes the habit.
            for (old, new, flipped) in [(8.0 * (-1.5_f64).exp2(), 1.0, false), (1.0, 2.0, true)] {
                pick(&mut f, &b, &cal, 1);
                let snap = f.snapshot(1000);
                assert!(approx(snap.affinity(&cal, &a), old));
                assert!(approx(snap.affinity(&cal, &b), new));
                assert_eq!(snap.is_latched(&cal, &a), !flipped);
                assert_eq!(snap.is_latched(&cal, &b), flipped);
            }

            let choices = [
                "c",
                "ca",
                "cal",
                "call",
                "calendar",
                "sl",
                "s",
                &"z".repeat(33),
            ];
            let items = [a, b, item("p", "a3")];
            let mut f = Frecency::load(scratch.path().join("seq"));
            let mut t: u64 = 20_000;
            for (key, pick, advance) in actions {
                t = t.saturating_add(advance);
                let chosen = item("p", key);
                let q = Query::new(choices[pick]);
                let valid = matches!(choices[pick], "ca" | "cal" | "call" | "calendar" | "sl");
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
    let tied = |prefix: &str, count| -> serde_json::Map<_, _> {
        (0..count)
            .map(|i| {
                (
                    format!("{prefix}{i:04}"),
                    serde_json::json!({"score":1.0,"at_unix_secs":7}),
                )
            })
            .collect()
    };
    let mut usage = tied("a/u", 700);
    usage.extend(tied("b/u", 700));
    let qa = tied("p/a", 1500);
    let qb = tied("p/b", 1000);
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
    let check_affinity = |snap: &FrecencySnapshot| {
        for i in 0..2050 {
            let q = Query::new(&format!("q{i:04}"));
            let entries = snap.query_affinities(&q);
            assert_eq!(
                entries.len(),
                usize::from(i < MAX_AFFINITY_ENTRIES),
                "{q:?}"
            );
            if i < MAX_AFFINITY_ENTRIES {
                assert_eq!(entries[&a], 1.0);
            }
        }
    };
    check_affinity(&f.snapshot(1000));
    let after = item("p", "after");
    f.record(&after, None, 1000);
    let snap = f.snapshot(1000);
    check_affinity(&snap);
    assert!(snap.contains_usage(&after));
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
