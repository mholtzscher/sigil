use super::*;
use tear_pbt::prelude::*;

const ZOOM: &str = "https://zoom.us/j/123?pwd=private";
const MEET: &str = "https://meet.google.com/abc-defg-hij";

fn event(id: &str, start: i64, url: &str) -> Event {
    Event {
        id: id.into(),
        title: "Design Review".into(),
        start,
        end: start + 3600,
        all_day: false,
        cancelled: false,
        declined: false,
        url: Some(url.into()),
        location: None,
        notes: None,
    }
}

fn check_standalone_link(field: usize, title: &str) {
    const LINK: &str = "https://zoom.us/j/123?pwd=abc!";
    let mut e = event("standalone", 0, "");
    e.title = title.into();
    let fields = [&mut e.url, &mut e.location, &mut e.notes];
    fields[field].replace(LINK.into());
    let single = select(vec![e.clone()], 0, &[]);
    assert_eq!(single.len(), 1);
    assert_eq!(destination(&single[0], 0), Some(LINK));

    for wrapped in [format!("Join <{LINK}>"), format!("Join \"{LINK}\"")] {
        let mut embedded = e.clone();
        [
            &mut embedded.url,
            &mut embedded.location,
            &mut embedded.notes,
        ][field]
            .replace(wrapped);
        let parsed = select(vec![embedded], 0, &single);
        assert_eq!(parsed.len(), 1);
        assert_eq!(destination(&parsed[0], 0), Some(LINK));
    }

    e.url = Some(LINK.into());
    e.location = Some(LINK.into());
    e.notes = Some(LINK.into());
    let merged = select(vec![e], 0, &single);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].key, single[0].key);
    assert_eq!(merged[0].ordinal, None);
    assert_eq!(destination(&merged[0], 0), Some(LINK));
    assert_eq!(merged[0].title, "Untitled meeting");
    let hits = rows(&merged, &Query::new(""), 0);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].data.title, "Untitled meeting");
    assert!(rows(&merged, &Query::new("Review"), 0).is_empty());
}

#[tear_pbt::test]
fn links_and_rows() {
    use Service::*;
    let forms = [
        ("app.slack.com/huddle/T1/C2", SlackHuddle, "Slack Huddle"),
        ("my-team.slack.com/huddle/C2", SlackHuddle, "Slack Huddle"),
        ("meet.google.com/abc-defg-hij", GoogleMeet, "Google Meet"),
        ("teams.live.com/meet/123", Teams, "Microsoft Teams"),
        ("teams.microsoft.com/meet/42", Teams, "Microsoft Teams"),
        ("teams.live.com/l/meetup-join/a", Teams, "Microsoft Teams"),
        (
            "teams.microsoft.com/l/meetup-join/19%3ameeting%2Fabc/0",
            Teams,
            "Microsoft Teams",
        ),
        ("zoom.us/j/42", Zoom, "Zoom"),
        ("us02web.zoom.us/s/12", Zoom, "Zoom"),
        ("a.b.zoom.us/wc/join/34", Zoom, "Zoom"),
        ("zoom.us/my/alex", Zoom, "Zoom"),
    ];
    let invalid = [
        "http://zoom.us/j/42",
        "zoommtg://zoom.us/j/42",
        "https://user:pw@zoom.us/j/42",
        "https://zoom.us:444/j/42",
        "https://zoom.us.example.org/j/42",
        "https://fakezoom.us/j/42",
        "https://zoom.us/j/42a",
        "https://zoom.us/wc/join/",
        "https://zoom.us/my/",
        "https://zoom.us/s/42/more",
        "https://example.org/?url=https://zoom.us/j/42",
        "https://meet.google.com/abc-d3fg-hij",
        "https://meet.google.com/abcd-efg-hij",
        "https://sub.meet.google.com/abc-defg-hij",
        "https://teams.microsoft.com/l/meetup-join/",
        "https://teams.live.com/meet/id",
        "https://teams.live.com.example.org/meet/123",
        "https://app.slack.com/huddle/team/",
        "https://a.b.slack.com/huddle/C2",
        "https://workspace.slack.com/huddle/C2/extra",
    ];
    property((gens::usize_range(0..=forms.len()-1), gens::usize_range(0..=2), gens::usize_range(0..=9)), move |_, (i, field, n)| {
        let titles = [
            "Review https://meet.google.com/abc-defg-hij",
            "Review Passcode: 123",
            "Review password=secret",
            "Review pwd=abc!",
            "Review Passcode secret",
            "Review Password abc!",
        ];
        check_standalone_link(field, titles[n % titles.len()]);
        let (path, service, label) = forms[i];
        let url = format!("https://{path}?pwd=private%2B{n}&x=a%20b#anchor");
        let mut e = event("source-id", 0, "");
        let text = format!("{} Join {url} then {url}", invalid.join("\n"));
        [ &mut e.url, &mut e.location, &mut e.notes ][field].replace(text);
        let meetings = select(vec![e], 0, &[]);
        assert_eq!(meetings.len(), 1);
        let m = &meetings[0];
        assert_eq!(m.service, service);
        assert_eq!(destination(m, 0), Some(url.as_str()));
        for q in ["", "IGN rev", &label[1..].to_uppercase()] {
            let hits = rows(&meetings, &Query::new(q), 0);
            assert_eq!(hits.len(), 1);
            let hit = &hits[0];
            assert_eq!(hit.item.plugin, PluginId("calendar"));
            assert_eq!(hit.item.key, m.key);
            assert_eq!(hit.data.key, m.key);
            assert_eq!(hit.data.title, "Design Review");
            assert_eq!(hit.data.subtitle, Some(format!("Now · {label}")));
            assert!(hit.data.sensitive.is_some());
            assert!(matches!(&hit.data.actions.primary().run, Run::Plugin(p) if p.0.as_ref() == m.key.as_str()));
        }
        for q in ["private", "source-id", "anchor", "https", "Now"] {
            assert!(!m.key.as_str().contains(q));
            assert!(rows(&meetings, &Query::new(q), 0).is_empty());
        }
    }).slow_case_ms(Some(10_000)).total_generation_timeout_ms(Some(120_000)).check();
}

#[tear_pbt::test]
fn time_and_order() {
    property(
        (gens::usize_range(0..=12), gens::bool()),
        |_, (shift, reverse)| {
            let now = shift as i64 - 6;
            let mut events = vec![];
            for (id, start, title) in [
                ("series", -3601, "   "),
                ("z", 0, "A"),
                ("a", 0, "B"),
                ("b", 0, "B"),
                ("next", 1, "A"),
                ("minute", 60, "A"),
                ("later", 61, "A"),
                ("series", 1800, "A"),
            ] {
                let mut e = event(id, now + start, ZOOM);
                e.title = title.into();
                e.end = now + 1801;
                events.push(e);
            }
            let mut bad = event("excluded", now + 1, MEET);
            events.extend([
                event("", now, MEET),
                event("future", now + 1801, MEET),
                Event {
                    declined: true,
                    ..bad.clone()
                },
                Event {
                    cancelled: true,
                    ..bad.clone()
                },
                Event {
                    all_day: true,
                    ..bad.clone()
                },
                Event {
                    end: now + 1,
                    ..bad.clone()
                },
                Event {
                    start: now + 2,
                    end: now + 1,
                    ..bad.clone()
                },
            ]);
            bad.start = now - 1;
            bad.end = now;
            events.push(bad);
            events.rotate_left(shift);
            if reverse {
                events.reverse();
            }
            let ms = select(events, now, &[]);
            assert_eq!(
                ms.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
                ["series", "z", "a", "b", "next", "minute", "later", "series"]
            );
            assert_eq!(ms[0].title, "Untitled meeting");
            assert_eq!(
                ms.iter()
                    .map(|m| &m.key)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                ms.len()
            );
            let hits = rows(&ms, &Query::new(""), now);
            assert_eq!(hits.len(), ms.len());
            for ((hit, m), when) in hits.iter().zip(&ms).zip([
                "Now",
                "Now",
                "Now",
                "Now",
                "In 1 min",
                "In 1 min",
                "In 2 min",
                "In 30 min",
            ]) {
                assert_eq!(hit.item.key, m.key);
                assert_eq!(hit.data.subtitle, Some(format!("{when} · Zoom")));
                assert_eq!(destination(m, now + 1800), Some(ZOOM));
                assert_eq!(destination(m, now + 1801), None);
            }
            assert!(rows(&ms, &Query::new(""), now + 1801).is_empty());
            assert_eq!(destination(&ms[7], now - 1), None);
            assert_eq!(rows(&ms, &Query::new(""), now - 1).len(), 7);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn refresh_identity() {
    property(gens::vec(gens::usize_range(0..=4), 1..=12), |_, steps| {
        let other = "https://zoom.us/j/123?pwd=second";
        let fragment = "https://zoom.us/j/123?pwd=private#alt";
        let mut previous = Vec::new();
        let mut seen = HashMap::new();
        for step in steps {
            let mut e = event("series", 0, ZOOM);
            e.location = Some(format!("{MEET} https://ZOOM.US:443/j/123?pwd=private"));
            e.notes = Some(format!("{other} {MEET}"));
            let duplicate = event("series", 0, fragment);
            let (events, expected) = match step {
                0 => (vec![e, duplicate], vec![ZOOM, MEET, other, fragment]),
                1 => (vec![duplicate, e], vec![fragment, ZOOM, MEET, other]),
                2 => (vec![duplicate], vec![fragment]),
                3 => (vec![event("replacement", 0, ZOOM)], vec![ZOOM]),
                _ => (vec![], vec![]),
            };
            let current = select(events, 0, &previous);
            assert_eq!(current.len(), expected.len());
            let hits = rows(&current, &Query::new("OOm"), 0);
            let mut zoom = 0;
            for (m, url) in current.iter().zip(expected) {
                assert_eq!(destination(m, 0), Some(url));
                let identity = (m.id.clone(), m.start, url);
                if let Some(old) = seen.insert(m.key.clone(), identity.clone()) {
                    assert_eq!(old, identity);
                }
                for old in &previous {
                    if old.id == m.id && destination(old, 0) == Some(url) {
                        assert_eq!(old.key, m.key);
                    }
                }
                if url == MEET {
                    assert_eq!(m.ordinal, None);
                } else {
                    let hit = &hits[zoom];
                    zoom += 1;
                    assert_eq!(hit.item.key, m.key);
                    let ordinal = (current.len() > 1).then_some(zoom);
                    assert_eq!(m.ordinal, ordinal);
                    let suffix = ordinal.map_or_else(String::new, |n| format!(" {n}"));
                    assert_eq!(hit.data.subtitle, Some(format!("Now · Zoom{suffix}")));
                }
            }
            assert_eq!(hits.len(), zoom);
            previous = current;
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
