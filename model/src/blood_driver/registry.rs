//! A2 property: generated coherent registry segments drive the real Blood
//! driver registry endpoint (one JSON line per segment) and the actual
//! per-action steps are checked after every action: startup publish
//! visibility, reserved keys, queue drain before readiness, and
//! replace/disable/stop retiring stale tokens.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

#[derive(Debug, Deserialize)]
struct Step {
    accepted: bool,
    ready: bool,
    items: Vec<String>,
    delivered: u64,
    stale_routable: bool,
}

#[derive(Debug, Deserialize)]
struct Out {
    steps: Vec<Step>,
}

const EMPTY: &[&str] = &[];
const CMD: &[&str] = &["fixture/command/open"];
const LIVE: &[&str] = &["fixture/command/open", "fixture/live"];
type Want = (bool, bool, &'static [&'static str], u64);

fn segment(kind: usize, queued: usize, flags: usize) -> (Vec<&'static str>, Vec<Want>) {
    let mut actions: Vec<&'static str> = Vec::new();
    let mut wants: Vec<Want> = Vec::new();
    let push =
        |a: &'static str, w: Want, actions: &mut Vec<&'static str>, wants: &mut Vec<Want>| {
            actions.push(a);
            wants.push(w);
        };
    match kind {
        0 => {
            let before = flags & 1 == 1;
            let after = 1 + ((flags >> 1) & 1);
            let visible = if before { LIVE } else { CMD };
            push("start", (true, false, EMPTY, 0), &mut actions, &mut wants);
            if before {
                push("publish", (true, false, EMPTY, 0), &mut actions, &mut wants);
            }
            for _ in 0..queued {
                push("panel", (true, false, EMPTY, 0), &mut actions, &mut wants);
            }
            push("ready", (false, false, EMPTY, 0), &mut actions, &mut wants);
            push(
                "drain",
                (true, false, EMPTY, queued as u64),
                &mut actions,
                &mut wants,
            );
            push("ready", (true, true, visible, 0), &mut actions, &mut wants);
            for _ in 0..after {
                push("panel", (true, true, visible, 1), &mut actions, &mut wants);
            }
            if !before {
                push("publish", (true, true, LIVE, 0), &mut actions, &mut wants);
            }
        }
        1 => {
            for (a, w) in [
                ("start", (true, false, EMPTY, 0)),
                ("publish", (true, false, EMPTY, 0)),
                ("ready", (true, true, LIVE, 0)),
                ("replace", (true, false, EMPTY, 0)),
                ("ready", (true, true, CMD, 0)),
                ("stale_publish", (false, true, CMD, 0)),
                ("publish", (true, true, LIVE, 0)),
            ] {
                push(a, w, &mut actions, &mut wants);
            }
        }
        _ => {
            for (a, w) in [
                ("start", (true, false, EMPTY, 0)),
                ("ready", (true, true, CMD, 0)),
                ("publish", (true, true, LIVE, 0)),
                ("disable", (true, false, EMPTY, 0)),
                ("panel", (false, false, EMPTY, 0)),
                ("stale_publish", (false, false, EMPTY, 0)),
                ("replace", (true, false, EMPTY, 0)),
                ("ready", (true, true, CMD, 0)),
                ("publish", (true, true, LIVE, 0)),
                ("stop", (true, false, EMPTY, 0)),
                ("stale_publish", (false, false, EMPTY, 0)),
            ] {
                push(a, w, &mut actions, &mut wants);
            }
        }
    }
    (actions, wants)
}

fn check_steps(steps: &[Step], wants: &[Want], label: &str) {
    assert_eq!(steps.len(), wants.len(), "{label}: step count");
    for (i, (step, want)) in steps.iter().zip(wants).enumerate() {
        assert!(
            !step.stale_routable,
            "{label} step{i}: stale token never routable"
        );
        assert!(
            step.items
                .iter()
                .all(|i| i != "fixture/command/fake" && i != "fixture/retired"),
            "{label} step{i}: reserved/stale items never visible {:?}",
            step.items
        );
        if let Some(pos) = step.items.iter().position(|i| i == "fixture/live") {
            assert_eq!(
                step.items.first().map(String::as_str),
                Some(CMD[0]),
                "{label} step{i}: command item before own items"
            );
            assert!(pos > 0, "{label} step{i}: live item after command item");
        }
        assert_eq!(step.accepted, want.0, "{label} step{i}: accepted");
        assert_eq!(step.ready, want.1, "{label} step{i}: ready");
        let got: Vec<&str> = step.items.iter().map(String::as_str).collect();
        assert_eq!(got.as_slice(), want.2, "{label} step{i}: items");
        assert_eq!(step.delivered, want.3, "{label} step{i}: delivered");
    }
}

#[tear_pbt::test]
fn blood_registry_lifecycle_segments() {
    property(
        (
            gens::usize_range(0..=2usize),
            gens::usize_range(1..=3usize),
            gens::usize_range(0..=3usize),
        ),
        |cx, (kind, queued, flags)| {
            cx.collect(match kind {
                0 => "startup-replay",
                1 => "replace-stale",
                _ => "disable-stop",
            });
            let (actions, wants) = segment(kind, queued, flags);
            let mut driver = Driver::open().expect("open driver");
            let out: Out = driver
                .request(serde_json::json!({ "event": "registry", "actions": actions }))
                .expect("registry request");
            let label = format!("kind={kind} queued={queued} flags={flags} actions={actions:?}");
            check_steps(&out.steps, &wants, &label);
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
