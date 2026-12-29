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
    assert_eq!(
        destination(&single[0], &single[0].destinations[0].key, 0),
        Some(LINK)
    );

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
        assert_eq!(parsed[0].key, single[0].key);
        assert_eq!(parsed[0].destinations[0].key, single[0].destinations[0].key);
        assert_eq!(
            destination(&parsed[0], &parsed[0].destinations[0].key, 0),
            Some(LINK)
        );
    }

    e.url = Some(LINK.into());
    e.location = Some(LINK.into());
    e.notes = Some(LINK.into());
    let merged = select(vec![e], 0, &single);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].key, single[0].key);
    assert_eq!(merged[0].destinations.len(), 1);
    assert_eq!(merged[0].destinations[0].key, single[0].destinations[0].key);
    assert_eq!(
        destination(&merged[0], &merged[0].destinations[0].key, 0),
        Some(LINK)
    );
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
        assert_eq!(m.destinations.len(), 1);
        let destination_row = &m.destinations[0];
        assert_eq!(destination_row.service, service);
        assert_eq!(destination_row.ordinal, None);
        assert_eq!(destination(m, &destination_row.key, 0), Some(url.as_str()));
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
            assert_eq!(hit.data.actions.len(), 1);
            assert_eq!(hit.data.actions.primary().title, "Join");
            assert!(matches!(&hit.data.actions.primary().run, Run::Plugin(p) if p.0.as_ref() == destination_row.key.as_str()));
        }
        for q in ["private", "source-id", "anchor", "https", "Now"] {
            assert!(!m.key.as_str().contains(q));
            assert!(!destination_row.key.as_str().contains(q));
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
            let mut reordered = events.clone();
            reordered.reverse();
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
            // Ids above repeat with different starts ("series") and starts
            // repeat with different ids ("z"/"a"/"b"): identities must all differ.
            assert_eq!(
                ms.iter()
                    .map(|m| m.identity())
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                ms.len()
            );
            for m in &ms {
                let labeled = m.labeled_destinations();
                assert_eq!(
                    labeled,
                    vec![(m.destinations[0].key.clone(), "Zoom".to_string())]
                );
                assert_eq!(destination(m, &labeled[0].0, now), Some(ZOOM));
            }
            // Empty previous (as after a cleared failed read) and reordered
            // input must reproduce the same identity for the same occurrence.
            let reselected = select(reordered, now, &[]);
            assert_eq!(reselected.len(), ms.len());
            for m in &ms {
                let again = reselected
                    .iter()
                    .find(|r| r.id == m.id && r.start == m.start)
                    .unwrap();
                assert!(again.identity() == m.identity());
                assert_eq!(
                    destination(again, &again.labeled_destinations()[0].0, now),
                    Some(ZOOM)
                );
            }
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
                assert_eq!(
                    destination(m, &m.destinations[0].key, now + 1800),
                    Some(ZOOM)
                );
                assert_eq!(destination(m, &m.destinations[0].key, now + 1801), None);
            }
            assert!(rows(&ms, &Query::new(""), now + 1801).is_empty());
            assert_eq!(
                destination(&ms[7], &ms[7].destinations[0].key, now - 1),
                None
            );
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
        let mut seen_occurrences = HashMap::new();
        let mut identities_by_occurrence: HashMap<(String, i64), MeetingIdentity> = HashMap::new();
        let mut occurrences_by_identity: HashMap<MeetingIdentity, (String, i64)> = HashMap::new();
        for step in steps {
            let mut e = event("series", 0, ZOOM);
            e.location = Some(format!("{MEET} https://ZOOM.US:443/j/123?pwd=private"));
            e.notes = Some(format!("{other} {MEET}"));
            let duplicate = event("series", 0, fragment);
            let (events, expected, titles, labels, subtitle) = match step {
                0 => (
                    vec![e, duplicate],
                    vec![ZOOM, MEET, other, fragment],
                    vec!["Zoom 1", "Google Meet", "Zoom 2", "Zoom 3"],
                    vec!["Zoom 1", "Google Meet", "Zoom 2", "Zoom 3"],
                    "Now · 4 join options",
                ),
                1 => (
                    vec![duplicate, e],
                    vec![fragment, ZOOM, MEET, other],
                    vec!["Zoom 1", "Zoom 2", "Google Meet", "Zoom 3"],
                    vec!["Zoom 1", "Zoom 2", "Google Meet", "Zoom 3"],
                    "Now · 4 join options",
                ),
                2 => (
                    vec![duplicate],
                    vec![fragment],
                    vec!["Join"],
                    vec!["Zoom"],
                    "Now · Zoom",
                ),
                3 => (
                    vec![event("replacement", 0, ZOOM)],
                    vec![ZOOM],
                    vec!["Join"],
                    vec!["Zoom"],
                    "Now · Zoom",
                ),
                _ => (vec![], vec![], vec![], vec![], ""),
            };
            let current = select(events, 0, &previous);
            assert_eq!(current.len(), usize::from(!expected.is_empty()));
            let query = if matches!(step, 0 | 1) {
                "oogle"
            } else {
                "OOm"
            };
            let hits = rows(&current, &Query::new(query), 0);
            assert_eq!(hits.len(), usize::from(!expected.is_empty()));
            if let Some(m) = current.first() {
                let hit = &hits[0];
                assert_eq!(hit.item.key, m.key);
                assert_eq!(hit.data.actions.len(), expected.len());
                assert_eq!(
                    hit.data
                        .actions
                        .iter()
                        .map(|a| a.title.as_ref())
                        .collect::<Vec<_>>(),
                    titles
                );
                assert_eq!(hit.data.subtitle.as_deref(), Some(subtitle));
                assert_eq!(destination(m, &m.key, 0), None);
                let labeled = m.labeled_destinations();
                assert_eq!(
                    labeled
                        .iter()
                        .map(|(_, label)| label.as_str())
                        .collect::<Vec<_>>(),
                    labels
                );
                assert_eq!(
                    labeled.iter().map(|(key, _)| key).collect::<Vec<_>>(),
                    m.destinations.iter().map(|d| &d.key).collect::<Vec<_>>()
                );
                for ((key, _), &url) in labeled.iter().zip(&expected) {
                    assert_eq!(destination(m, key, 0), Some(url));
                }
                let occurrence = (m.id.clone(), m.start);
                // Same occurrence keeps its identity even when the previous
                // step was empty (previous cleared, as after a failed read);
                // a new occurrence (other id, same start) must not reuse one.
                let occurrence_identity = m.identity();
                if let Some(old) =
                    identities_by_occurrence.insert(occurrence.clone(), occurrence_identity.clone())
                {
                    assert!(old == occurrence_identity);
                } else {
                    assert!(!occurrences_by_identity.contains_key(&occurrence_identity));
                }
                occurrences_by_identity.insert(occurrence_identity, occurrence.clone());
                if let Some(old) = seen_occurrences.insert(m.key.clone(), occurrence.clone()) {
                    assert_eq!(old, occurrence);
                }
                let previous_occurrence = previous
                    .first()
                    .filter(|old| old.id == m.id && old.start == m.start);
                if let Some(old) = previous_occurrence {
                    assert_eq!(old.key, m.key);
                }
                for (action, &url) in hit.data.actions.iter().zip(&expected) {
                    let Run::Plugin(payload) = &action.run else {
                        panic!("calendar action must carry a destination payload");
                    };
                    let payload_key: ItemKey = payload.0.as_ref().into();
                    assert_eq!(destination(m, &payload_key, 0), Some(url));
                    let identity = (m.id.clone(), m.start, url);
                    if let Some(old) = seen.insert(payload_key.clone(), identity.clone()) {
                        assert_eq!(old, identity);
                    }
                    if let Some(old) = previous_occurrence {
                        for old_destination in &old.destinations {
                            if destination(old, &old_destination.key, 0) == Some(url) {
                                assert_eq!(old_destination.key, payload_key);
                            }
                        }
                    }
                }
            }
            previous = current;
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn time_sensitive_window() {
    // Explicit (start - now, expected attention) for one meeting per entry.
    const CASES: [(i64, Option<Attention>); 8] = [
        (-301, None),
        (-1, None),
        (0, None),
        (1, Some(Attention::TimeSensitive)),
        (299, Some(Attention::TimeSensitive)),
        (300, Some(Attention::TimeSensitive)),
        (301, None),
        (1800, None),
    ];
    property(gens::usize_range(0..=4), |_, base_index| {
        let now = [0, -7200, 1_700_000_000, i64::MAX - 7200, i64::MIN + 7200][base_index];
        for (offset, expected) in CASES {
            let start = now.saturating_add(offset);
            let mut e = event("meeting", start, ZOOM);
            e.end = now.saturating_add(3600).max(start.saturating_add(1));
            let hits = rows(&select(vec![e], now, &[]), &Query::new(""), now);
            assert_eq!(hits.len(), 1, "start-now={offset}");
            assert_eq!(hits[0].data.attention, expected, "start-now={offset}");
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
