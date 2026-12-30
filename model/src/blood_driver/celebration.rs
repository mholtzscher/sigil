//! Celebration sequences vs the real driver: one request drives a fresh production
//! overlay (driver_celebration.blood) over generated steps; expectations come from
//! the sent steps and earlier rows only.
use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;
// (id, duration_ms, representative_ms) per shell/src/celebration.rs Kind.
const KINDS: [(&str, u64, i64); 8] = [
    ("confetti", 4_000, 1_200),
    ("fireworks", 5_000, 1_500),
    ("snow", 6_000, 3_000),
    ("spell", 3_000, 1_000),
    ("fire", 8_000, 2_500),
    ("blood", 12_000, 6_000),
    ("wasted", 6_000, 2_500),
    ("rage", 15_000, 9_680),
];
const DELTAS: [u64; 6] = [0, 15, 16, 17, 100, 1_000];
#[derive(Debug, Deserialize)]
struct Row {
    active: String,
    deadline_ms: u64,
    render_ms: i64,
    poll: bool,
}
#[derive(Debug, Deserialize)]
struct Out {
    rows: Vec<Row>,
}
#[derive(Clone, Copy, Serialize)]
struct Step {
    start: &'static str,
    now_ms: u64,
    reduced: bool,
}
#[tear_pbt::test]
fn blood_driver_celebration_sequences() {
    let seq = gens::vec(
        gens::tuple((
            gens::usize_range(0..=3usize),
            gens::usize_range(0..=7usize),
            gens::usize_range(0..=5usize),
            gens::bool(),
        )),
        3..=8usize,
    );
    property(seq, |_cx, raw| {
        // Step 0 always starts; later: 1 replace, 2 toggle reduced, 3 exact deadline.
        let (mut now, mut reduced, mut deadline) = (0u64, false, 0u64);
        let mut steps: Vec<Step> = Vec::new();
        for (i, &(act, k, d, red)) in raw.iter().enumerate() {
            let exact = act == 3 && deadline > now;
            let mut start = "";
            if i == 0 {
                reduced = red;
                start = KINDS[k].0;
            } else {
                match act {
                    1 => start = KINDS[k].0,
                    2 => reduced = !reduced,
                    _ => {}
                }
                if exact {
                    now = deadline;
                } else {
                    now += DELTAS[d];
                }
            }
            if !start.is_empty() {
                deadline = now + KINDS[k].1;
            }
            steps.push(Step {
                start,
                now_ms: now,
                reduced,
            });
        }
        let mut d = Driver::open().expect("open driver");
        let out: Out = d
            .request(serde_json::json!({"event": "celebration", "steps": steps}))
            .expect("celebration request");
        assert_eq!(out.rows.len(), steps.len(), "row count");
        // Latest start (set by step 0 before first use) and last rendered job.
        let (mut latest, mut started) = (KINDS[0], 0u64);
        let (mut last_t, mut last_red) = (0u64, false);
        for (i, (s, r)) in steps.iter().zip(&out.rows).enumerate() {
            if !s.start.is_empty() {
                latest = *KINDS.iter().find(|k| k.0 == s.start).unwrap();
                started = s.now_ms;
            }
            let (id, dur, repl) = latest;
            let want = if s.reduced {
                repl
            } else {
                i64::try_from(s.now_ms - started).unwrap()
            };
            if s.now_ms >= started + dur {
                assert_eq!(
                    (r.active.as_str(), r.deadline_ms, r.render_ms, r.poll),
                    ("", 0, -1, false),
                    "expired step {i}"
                );
            } else {
                assert_eq!(
                    (r.active.as_str(), r.deadline_ms),
                    (id, started + dur),
                    "latest step {i}"
                );
                if !s.start.is_empty() || s.now_ms >= last_t + 16 && !(s.reduced && last_red) {
                    assert_eq!((r.render_ms, r.poll), (want, !s.reduced), "render step {i}");
                } else if s.now_ms >= last_t + 16 {
                    assert_eq!((r.render_ms, r.poll), (-1, false), "reduced-held step {i}");
                } else {
                    assert_eq!(r.render_ms, -1, "gate step {i}");
                }
            }
            if r.render_ms != -1 {
                (last_t, last_red) = (s.now_ms, s.reduced);
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
