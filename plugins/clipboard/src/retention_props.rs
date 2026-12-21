use super::{
    view_props::{Session, image},
    *,
};
use tear_pbt::prelude::*;

const DAY: i64 = 86400;

#[tear_pbt::test]
fn retention_boundaries() {
    let cases = gens::tuple((
        gens::constant_from([None, Some(0), Some(1), Some(2), Some(3), Some(4)]),
        gens::constant_from([0u32, 1, 30]),
        gens::constant_from(["panel", "restart", "open", "capture"]),
        gens::constant_from([false, true]),
    ));
    let report = property(cases, |cx, (limit, days, trigger, private)| {
        let settings = || Settings {
            max_entries: limit,
            max_age_days: days,
            ..Default::default()
        };
        let mut s = Session::open(crate::test_support::test_dir(), settings(), 0);
        cx.collect(trigger);
        cx.collect(format!("limit {limit:?}"));
        cx.collect(if private { "private" } else { "saved" });
        if private {
            s.toggle(true)
        }
        // One expired image, one exactly on the inclusive cutoff and a
        // same-second tie. The observed order must also survive a restart.
        s.capture(image(1, 1, false));
        s.now.store(1, Ordering::Relaxed);
        s.capture(image(2, 2, true));
        s.capture(Clip::text("tie"));
        let cap = limit.filter(|&n| n != 0).unwrap_or(4) as usize;
        let before = ["tie", "2 × 1", "1 × 1"];
        assert_eq!(titles(&s), before[..cap.min(if days == 0 { 2 } else { 3 })]);
        let now = 1 + i64::from(days) * DAY;
        s.now.store(now, Ordering::Relaxed);
        match trigger {
            "restart" => s = Session::open(s.dir, settings(), now),
            "panel" => s.registry.dispatch(&Event::PanelShown),
            "open" => {
                s.view = s
                    .registry
                    .open(&CommandRef {
                        plugin: PluginId("clipboard"),
                        command: CommandId("history"),
                    })
                    .outcome
                    .unwrap()
            }
            _ => s.capture(Clip::text("fresh")),
        }
        s.flush();
        let expected: &[&str] = match trigger {
            "restart" if private => &[],
            "capture" => &["fresh", "tie", "2 × 1"],
            _ => &["tie", "2 × 1"],
        };
        let expected = &expected[..expected.len().min(cap)];
        assert_eq!(titles(&s), expected, "exact survivors");
        let files = std::fs::read_dir(s.dir.path().join("clipboard/images"))
            .unwrap()
            .count();
        assert_eq!(
            files,
            usize::from(!private && expected.contains(&"2 × 1")),
            "orphan cleanup"
        );
        if trigger == "restart" && private {
            s.capture(Clip::text("after restart"));
            assert_eq!(s.sections()[0].title.as_deref(), Some("Incognito"));
            s.toggle(false);
            assert!(s.items().is_empty());
        }
    })
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
fn titles(s: &Session) -> Vec<&str> {
    s.items()
        .iter()
        .map(|i| match i.icon {
            Icon::Image(_) => i.masked_row.as_ref().unwrap().summary.as_str(),
            _ => i.title.as_str(),
        })
        .collect()
}

#[tear_pbt::test]
fn capture_policy() {
    let cases = gens::tuple((
        gens::constant_from([false, true]),
        gens::constant_from([12, TEXT_LIMIT, TEXT_LIMIT + 1]),
        gens::vec(
            gens::constant_from([
                "ignored",
                "concealed",
                "empty",
                "custom",
                "oversized",
                "empty text",
            ]),
            1..=6,
        ),
    ));
    let report = property(cases, |cx, (private, n, steps)| {
        let settings = || Settings {
            ignore_apps: vec!["skip".into()],
            ..Default::default()
        };
        let mut s = Session::open(crate::test_support::test_dir(), settings(), 0);
        if private {
            s.toggle(true)
        }
        let custom = vec![("private".into(), Arc::<[u8]>::from(&b"secret"[..]))];
        for step in steps {
            cx.collect(step);
            let clip = match step {
                "ignored" => Clip {
                    source_app: Some("skip".into()),
                    ..Clip::text("secret")
                },
                "concealed" => Clip {
                    concealed: true,
                    ..image(1, 1, false)
                },
                "custom" => Clip {
                    custom: custom.clone(),
                    ..Default::default()
                },
                "oversized" => Clip::text("a".repeat(TEXT_LIMIT + 1)),
                "empty text" => Clip::text(""),
                _ => Clip::default(),
            };
            s.capture(clip);
            assert!(s.items().is_empty(), "rejected {step}");
        }
        cx.collect(if n > TEXT_LIMIT {
            "oversized html"
        } else {
            "allowed html"
        });
        let html = "x".repeat(n);
        s.capture(Clip {
            html: Some(html.clone()),
            custom,
            source_app: Some("Skip".into()),
            ..Clip::text("visible")
        });
        if !private {
            s = Session::open(s.dir, settings(), 1)
        }
        assert_eq!(titles(&s), ["visible"]);
        let effects = s.run(0, "Copy");
        let [Effect::Copy(c)] = effects.as_slice() else {
            panic!("copy")
        };
        assert!(c.custom.is_empty());
        assert_eq!(c.text.as_deref(), Some("visible"));
        assert!(
            c.html.as_ref() == (n <= TEXT_LIMIT).then_some(&html),
            "html cap"
        );
    })
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn settings_errors() {
    let cases = gens::tuple((
        gens::constant_from(["max_age_days", "max_entries", "ignore_apps", "unknown"]),
        gens::constant_from(["-1", "true", "1.25", "\"bad\""]),
        gens::constant_from([false, true]),
    ));
    let report = property(cases, |cx, (field, bad, failed_on)| {
        cx.collect(field);
        assert!(
            serde_json::from_str::<Settings>(&format!("{{\"{field}\":{bad}}}")).is_err(),
            "invalid setting"
        );
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.max_age_days, 30);
        assert!(settings.max_entries.is_none() && settings.ignore_apps.is_empty());
        let mut s = Session::open(crate::test_support::test_dir(), settings, 0);
        if !failed_on {
            s.toggle(true);
            s.capture(Clip::text("private"))
        }
        cx.collect(if failed_on { "failed on" } else { "failed off" });
        let db =
            rusqlite::Connection::open(s.dir.path().join("clipboard/history.sqlite3")).unwrap();
        let sql = "CREATE TRIGGER reject BEFORE UPDATE ON settings
            BEGIN SELECT RAISE(FAIL,'locked'); END;";
        db.execute_batch(sql).unwrap();
        s.toggle(failed_on);
        assert!(s.items().is_empty());
        let warning = |s: &Session| {
            s.registry
                .search_job(Query::new("private"), Default::default(), 10)()[0]
                .data
                .subtitle
                .clone()
        };
        assert_eq!(warning(&s).as_deref(), Some("Setting not saved"));
        s.capture(image(1, 2, false));
        assert_eq!(
            s.sections()[0].title.as_deref(),
            Some(if failed_on { "Incognito" } else { "History" })
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM history", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            i64::from(!failed_on)
        );
        db.execute_batch("DROP TRIGGER reject").unwrap();
        s.toggle(!failed_on);
        assert_eq!(warning(&s), None);
    })
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
