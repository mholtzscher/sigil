use super::config_props::{ID, Inline, hits, run};
use super::*;
use tear_pbt::prelude::*;

fn portal(service: &Arc<Inline>, url: String) -> Registry {
    service.start(
        vec![LinkSpec {
            name: "Portal".into(),
            url,
            keyword: Some("go".into()),
            icon: None,
        }],
        None,
    )
}

#[tear_pbt::test]
fn published_expansion() {
    let template = concat!(
        r#"https://Example.org:443/{argument name="city" default="Tokyo"}"#,
        r#"/{argument name="city" | raw}"#
    );
    let report = property(
        (
            gens::constant_from([
                ("a+b", "a%2Bb"),
                ("日本", "%E6%97%A5%E6%9C%AC"),
                ("a #/", "a%20%23%2F"),
                ("{query}", "%7Bquery%7D"),
            ]),
            gens::constant_from(["Portal", "go \t ", "GO  "]),
            gens::constant_from([true, false]),
            gens::usize_range(0..=2),
        ),
        |cx, ((value, encoded), prefix, multi, clip)| {
            let dir = tempfile::tempdir().unwrap();
            let service = Arc::new(Inline::at(dir.path().into()));
            let mut url = template.to_string();
            let mut expected = format!("https://Example.org:443/{encoded}/{value}");
            if multi {
                url.push_str("/{query}/{query}");
                expected.push_str("/x%20y/x%20y");
            }
            if clip != 0 {
                url.push_str("/{clipboard}/{clipboard | raw}");
                expected.push_str(if clip == 1 { "//" } else { "/a%23%2F/a#/" });
            }
            let supplied = prefix == "GO  ";
            let q = if supplied {
                format!("{prefix}{value}  ")
            } else {
                prefix.to_owned()
            };
            cx.collect(["static", "empty clipboard", "text clipboard"][clip]);
            cx.collect(if supplied {
                "keyword"
            } else if prefix == "Portal" {
                "root"
            } else {
                "blank tail"
            });
            cx.collect(if multi { "multi" } else { "single" });
            let r = portal(&service, url);
            let hit = &hits(&r, &q)[0];
            assert!(matches!(&hit.data.icon,Icon::Favicon(s) if s=="https://example.org"));
            let fast = supplied && !multi;
            assert_eq!(
                matches!(
                    hit.data.actions.primary().run,
                    Run::Effect(Effect::OpenUrl(_))
                ),
                fast && clip == 0
            );
            if clip == 2 {
                *service.clipboard.lock().unwrap() = Some("a#/".into());
            }
            let mut outcome = run(&r, hit, "Open");
            if !fast {
                let Outcome::Push(mut form) = outcome else {
                    panic!("expected arguments")
                };
                let Screen::Form(fields) = form.screen() else {
                    panic!("expected form")
                };
                let fields = fields.fields;
                assert_eq!(fields.len(), if multi { 2 } else { 1 });
                assert_eq!(fields[0].label, "city");
                assert_eq!(fields[0].value, if supplied { value } else { "Tokyo" });
                if !supplied {
                    form.set_field(fields[0].id, value.into());
                }
                if multi {
                    assert_eq!(fields[1].label, "Query");
                    assert!(fields[1].value.is_empty());
                    assert!(matches!(form.submit(&r.host(ID)),Outcome::Done(e) if e.is_empty()));
                    assert!(service.take().is_empty());
                    form.set_field(fields[1].id, "x y".into());
                }
                outcome = form.submit(&r.host(ID));
            }
            let Outcome::Done(mut effects) = outcome else {
                panic!("expected URL")
            };
            if clip != 0 {
                assert!(effects.is_empty());
                effects = service.take();
            }
            let [Effect::OpenUrl(actual)] = effects.as_slice() else {
                panic!("single open")
            };
            assert_eq!(actual, &expected);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn local_clock() {
    let report = property(
        (
            gens::constant_from(["2024-02-29", "1999-12-31", "2000-01-01"]),
            gens::usize_range(0..=23),
            gens::usize_range(0..=59),
            gens::constant_from(["+00:00[UTC]", "+05:45[Asia/Kathmandu]"]),
        ),
        |cx, (date, h, m, zone)| {
            cx.collect(zone);
            let instant = format!("{date}T{h:02}:{m:02}:00{zone}")
                .parse::<jiff::Zoned>()
                .unwrap();
            let calls = std::cell::Cell::new(0);
            let t = Template::parse(concat!(
                r#"{date}/{time}/{datetime | raw}/"#,
                r#"{date format="%d/%m"}/{time format="%H:%M:%S" | raw}"#
            ))
            .unwrap();
            let expanded = t.expand_with(
                &[],
                "",
                || {
                    calls.set(calls.get() + 1);
                    instant.clone()
                },
                uuid::Uuid::nil,
            );
            assert_eq!(calls.get(), 1);
            assert_eq!(
                expanded,
                format!(
                    "{date}/{h:02}%3A{m:02}/{date} {h:02}:{m:02}/{}%2F{}/{h:02}:{m:02}:00",
                    &date[8..],
                    &date[5..7]
                )
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn favicon_boundaries() {
    let report = property(
        (
            gens::constant_from([
                ("https://x.test:8443/{}", Some("https://x.test:8443")),
                ("http://X.test?{}", Some("http://x.test")),
                ("https://x.test#{}", Some("https://x.test")),
                ("https://{}@x.test/", None),
                ("https://user:{}@x.test/", None),
            ]),
            gens::constant_from([
                "{query}",
                "{clipboard}",
                "{uuid}",
                "{date}",
                r#"{argument name="u" | raw}"#,
            ]),
        ),
        |cx, ((pattern, origin), slot)| {
            cx.collect(pattern);
            let dir = tempfile::tempdir().unwrap();
            let r = portal(
                &Arc::new(Inline::at(dir.path().into())),
                pattern.replace("{}", slot),
            );
            for q in ["Portal", "go tenant"] {
                if q != "Portal" && slot != "{query}" && !slot.starts_with("{argument") {
                    continue;
                }
                let hit = &hits(&r, q)[0];
                match origin {
                    Some(expected) => {
                        assert!(matches!(&hit.data.icon,Icon::Favicon(s) if s==expected))
                    }
                    None => assert!(matches!(hit.data.icon, Icon::Symbol("link"))),
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
