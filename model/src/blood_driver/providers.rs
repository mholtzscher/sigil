//! D8 provider drivers: a generated Rust AWS v1 catalog round-trips
//! through the real Blood driver and its rendered console URLs match
//! the Rust oracle; synthetic Klipy bodies parse through the real
//! Blood `parse_page` with directly known gif/preview expectations.
//! Fake URLs only; no network, profile, or vault.

use super::*;
use serde::Deserialize;
use sigil_aws::{Catalog, Environment};
use tear_pbt::prelude::*;

#[derive(Debug, Deserialize)]
struct AwsOut {
    catalog: Option<String>,
    #[serde(default)]
    urls: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct GifItemOut {
    slug: String,
    title: String,
    preview: String,
    gif: String,
}

#[derive(Debug, Deserialize)]
struct GifOut {
    error: Option<String>,
    #[serde(default)]
    has_next: bool,
    #[serde(default)]
    items: Vec<GifItemOut>,
}

const ACCOUNT_IDS: [&str; 5] = ["1+2&3", "000000000000", "snow-雪", "café/1", "plain_9"];
const ROLE_NAMES: [&str; 5] = [
    "Admin",
    "a+b/c=d e&f#g?h%雪é!*'()~.-_",
    "管理者 café",
    "Read Only",
    "",
];
const ACCOUNT_NAMES: [&str; 4] = ["Production", "café ops", "東京 Team", "alpha"];
const EMAILS: [&str; 3] = ["a@example.org", "", "x+y@example.org"];
const START_URLS: [&str; 2] = [
    "https://example.awsapps.com/start",
    "https://portal.example.org/start",
];
const CATALOG_REGIONS: [&str; 2] = ["us-east-1", "eu-west-1"];
const CONSOLE_REGIONS: [Option<&str>; 5] = [
    None,
    Some("us-east-1"),
    Some("eu-central-1"),
    Some("us-gov-west-1"),
    Some("cn-north-1"),
];
const GIF_LIMIT: u64 = 26214400;

#[tear_pbt::test]
fn blood_aws_driver_catalog_round_trip_and_console_urls() {
    property(
        (
            gens::vec(
                gens::tuple((
                    gens::usize_range(0..=4usize),
                    gens::usize_range(0..=3usize),
                    gens::usize_range(0..=2usize),
                    gens::usize_range(0..=4usize),
                    gens::bool(),
                )),
                0..=3,
            ),
            gens::tuple((
                gens::usize_range(0..=1usize),
                gens::usize_range(0..=1usize),
                gens::usize_range(0..=4usize),
                gens::u64_range(0..=9u64),
            )),
        ),
        |_cx, (picks, (start_pick, region_pick, console_pick, synced))| {
            let start_url = START_URLS[start_pick];
            let console_region = CONSOLE_REGIONS[console_pick];
            let environments: Vec<Environment> = picks
                .iter()
                .map(|&(acct, name, email, role, multi)| Environment {
                    account_id: ACCOUNT_IDS[acct].to_string(),
                    account_name: ACCOUNT_NAMES[name].to_string(),
                    email_address: EMAILS[email].to_string(),
                    role_name: ROLE_NAMES[role].to_string(),
                    multi_role: multi,
                })
                .collect();
            let catalog = Catalog {
                version: 1,
                start_url: start_url.to_string(),
                region: CATALOG_REGIONS[region_pick].to_string(),
                synced_at_unix: 1_700_000_000 + synced as i64,
                environments,
            };
            let text = serde_json::to_string(&catalog).expect("catalog json");
            let mut d = Driver::open().expect("open driver");
            let call = |d: &mut Driver, text: &str| -> AwsOut {
                d.request(serde_json::json!({
                    "event": "aws",
                    "catalog": text,
                    "start_url": start_url,
                    "default_console_region": console_region,
                }))
                .expect("aws driver request")
            };
            let out = call(&mut d, &text);
            let back: Catalog =
                serde_json::from_str(out.catalog.as_deref().expect("catalog returned"))
                    .expect("returned catalog parses");
            assert_eq!(back, catalog, "aws v1 catalog round-trips exactly");
            let want_urls: Vec<String> = catalog
                .environments
                .iter()
                .map(|e| e.console_url(start_url, console_region))
                .collect();
            assert_eq!(
                out.urls, want_urls,
                "rendered console urls match Rust oracle"
            );
            let mut v2 = catalog;
            v2.version = 2;
            let out = call(&mut d, &serde_json::to_string(&v2).expect("v2 json"));
            assert_eq!(out.catalog, None, "v2 catalog rejected");
            assert!(out.urls.is_empty(), "v2 urls empty");
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn gif_case(mode: usize) -> (serde_json::Value, Option<(&'static str, &'static str)>) {
    let preview = serde_json::json!({
        "xs": {"gif": {"url": "https://xs-gif", "size": 20}, "webp": {"url": "https://xs-webp", "size": 10}},
        "sm": {"gif": {"url": "https://sm-gif", "size": 5}, "webp": {"url": "https://sm-webp", "size": 7}}
    });
    let mut file = preview.clone();
    let want: Option<(&str, &str)> = match mode {
        0 => {
            file["hd"] = serde_json::json!({"gif": {"url": "https://hd", "size": GIF_LIMIT}});
            file["md"] = serde_json::json!({"gif": {"url": "https://md", "size": 1}});
            Some(("https://hd", "https://sm-gif"))
        }
        1 => {
            file["hd"] = serde_json::json!({"gif": {"url": "https://hd", "size": GIF_LIMIT + 1}});
            file["md"] = serde_json::json!({"gif": {"url": "https://md"}});
            Some(("https://md", "https://sm-gif"))
        }
        2 => {
            file["hd"] = serde_json::json!({"gif": {"url": "http://hd", "size": 1}});
            file["sm"] = serde_json::json!({"gif": {"url": "https://sm", "size": GIF_LIMIT}, "webp": {"url": "https://sm-webp", "size": 7}});
            Some(("https://sm", "https://sm-webp"))
        }
        3 => {
            file["md"] = serde_json::json!({"gif": {"url": "https://md", "size": GIF_LIMIT + 1}});
            file["sm"] = serde_json::json!({"gif": {"url": "http://sm", "size": 1}});
            file["xs"] = serde_json::json!({"gif": {"url": "https://xs"}});
            Some(("https://xs", "https://xs"))
        }
        4 => {
            for name in ["hd", "md", "sm", "xs"] {
                file[name] = serde_json::json!({"gif": {"url": format!("https://{name}"), "size": GIF_LIMIT + 1}});
            }
            None
        }
        _ => {
            file["md"] = serde_json::json!({"gif": {"url": "https://md", "size": 3}});
            file["xs"] = serde_json::json!({"webp": {"url": "https://xs-webp-only", "size": 10}});
            file["sm"] = serde_json::json!({});
            Some(("https://md", "https://xs-webp-only"))
        }
    };
    let _ = preview;
    (file, want)
}

#[tear_pbt::test]
fn blood_gif_driver_parse_page_variants() {
    property(
        gens::tuple((
            gens::usize_range(0..=7usize),
            gens::usize_range(0..=3usize),
            gens::usize_range(0..=2usize),
        )),
        |_cx, (mode, next_pick, title_pick)| {
            let mut d = Driver::open().expect("open driver");
            let call = |d: &mut Driver, body: &str| -> GifOut {
                d.request(serde_json::json!({"event": "gif", "body": body}))
                    .expect("gif driver request")
            };
            if mode >= 6 {
                let body = if mode == 6 {
                    "{\"data\":{\"data\":[{\"slug\":\"x\""
                } else {
                    "{\"data\":{\"has_next\":true,\"data\":42}}"
                };
                let out = call(&mut d, body);
                assert_eq!(out.error.as_deref(), Some("Klipy request failed"), "incomplete body is plain error");
                assert!(out.items.is_empty(), "incomplete body has no items");
                assert!(!out.has_next, "incomplete body has_next false");
                return;
            }
            let (file, want) = gif_case(mode);
            let mut kept = serde_json::json!({"slug": "x", "file": file});
            let want_title = match title_pick {
                0 => {
                    kept["title"] = serde_json::json!("Real title");
                    "Real title"
                }
                1 => {
                    kept["title"] = serde_json::json!("");
                    "x"
                }
                _ => "x",
            };
            let noise = vec![
                serde_json::json!({}),
                serde_json::json!({"slug": ""}),
                serde_json::json!({"slug": "plain", "file": {"xs": {"gif": {"url": "http://plain", "size": 1}}}}),
                serde_json::json!({"slug": "webp-only", "file": {"xs": {"webp": {"url": "https://webp-only", "size": 1}}}}),
            ];
            let mut rows = noise;
            rows.push(kept);
            let mut data = serde_json::json!({"data": rows});
            let want_next = match next_pick {
                0 => {
                    data["has_next"] = serde_json::json!(true);
                    true
                }
                1 => {
                    data["has_next"] = serde_json::json!(false);
                    false
                }
                2 => {
                    data["has_next"] = serde_json::json!("yes");
                    false
                }
                _ => false,
            };
            let body = serde_json::to_string(&serde_json::json!({"data": data})).expect("page json");
            let out = call(&mut d, &body);
            assert_eq!(out.error, None, "valid page has no error");
            assert_eq!(out.has_next, want_next, "has_next only from boolean flag");
            match want {
                None => assert!(out.items.is_empty(), "over-limit everywhere yields no items"),
                Some((gif, preview)) => {
                    assert_eq!(out.items.len(), 1, "noise rows skipped, kept row remains");
                    let item = &out.items[0];
                    assert_eq!((item.slug.as_str(), item.title.as_str()), ("x", want_title), "slug and title fallback");
                    assert_eq!((item.gif.as_str(), item.preview.as_str()), (gif, preview), "directly known gif/preview variant");
                    assert!(item.gif.starts_with("https://") && item.preview.starts_with("https://"), "returned urls are https");
                }
            }
        },
    )
    .runs(32)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Debug, Deserialize)]
struct AwsSyncStepOut {
    transition: String,
    delay: u64,
}

#[derive(Debug, Deserialize)]
struct AwsSyncOut {
    steps: Vec<AwsSyncStepOut>,
    terminal: String,
    calls: u64,
    #[serde(default)]
    catalog: Vec<String>,
}

#[tear_pbt::test]
fn blood_aws_sync_driver_transitions() {
    property(
        (
            gens::usize_range(0..=5usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=1usize),
            gens::usize_range(0..=2usize),
        ),
        |_cx, (kind, ttl_pick, int_pick, pend, slow, rate_pick)| {
            let mut interval = [1u64, 2, 5][int_pick];
            let (ttl, polls, rate_accounts, repeat): (u64, Vec<&str>, u64, bool) = match kind {
                0 => {
                    let mut script = vec!["pending"; pend];
                    script.extend(vec!["slow_down"; slow]);
                    script.push("ready");
                    (
                        [30u64, 600, 10000][ttl_pick],
                        script,
                        rate_pick as u64,
                        false,
                    )
                }
                1 => {
                    let mut script = vec!["pending"; pend];
                    script.push("denied");
                    (600, script, 0, false)
                }
                2 => (0, vec!["ready"], 0, false),
                3 => (3, vec!["ready"], 0, false),
                4 => (600, vec!["ready"], 3 + rate_pick as u64, false),
                _ => (600, vec!["ready"], 0, true),
            };
            if kind == 3 {
                interval = 10;
            } else if kind >= 4 {
                interval = 5;
            }
            let mut d = Driver::open().expect("open driver");
            let out: AwsSyncOut = d
                .request(serde_json::json!({
                    "event": "aws-sync", "ttl": ttl, "interval": interval,
                    "polls": polls, "rate_accounts": rate_accounts, "repeat_page": repeat,
                }))
                .expect("aws-sync driver request");
            assert!(!out.steps.is_empty(), "sync made progress");
            assert!(
                out.steps.iter().all(|s| s.delay <= 600),
                "delays bounded by ttl cap"
            );
            let waiting = out
                .steps
                .iter()
                .filter(|s| s.transition == "waiting")
                .count();
            let fetching = out
                .steps
                .iter()
                .filter(|s| s.transition == "fetching")
                .count();
            let last = out.steps.last().expect("last step");
            assert_eq!(
                last.transition == "done",
                out.terminal == "done",
                "terminal step is last"
            );
            match kind {
                0 => {
                    assert_eq!(out.terminal, "done", "scripted success completes");
                    assert_eq!(
                        out.catalog,
                        ["222/Admin", "111/Admin", "111/ReadOnly", "333/Admin"],
                        "literal catalog on success"
                    );
                    assert_eq!(
                        (waiting, fetching),
                        (1, 1),
                        "one browser launch, one fetch phase"
                    );
                    assert_eq!(
                        out.calls,
                        2 + polls.len() as u64 + 2 + rate_accounts + 3,
                        "exactly one provider call per scripted step"
                    );
                    if slow == 1 {
                        assert!(
                            out.steps.iter().any(|s| s.delay == interval + 5),
                            "slow_down lengthens the next poll delay"
                        );
                    }
                }
                1 => {
                    assert_eq!(
                        out.terminal, "failed:access-denied",
                        "denial fails the sync"
                    );
                    assert!(out.catalog.is_empty(), "no partial catalog on denial");
                    assert_eq!((waiting, fetching), (1, 0), "launched once, never fetched");
                    assert_eq!(out.calls, 2 + polls.len() as u64, "no call after denial");
                }
                2 => {
                    assert_eq!(
                        out.terminal, "failed:expired",
                        "zero ttl expires at authorize"
                    );
                    assert!(out.catalog.is_empty(), "no partial catalog on zero ttl");
                    assert_eq!(
                        (waiting, out.calls),
                        (0, 2),
                        "no launch and no poll on zero ttl"
                    );
                }
                3 => {
                    assert_eq!(
                        out.terminal, "failed:expired",
                        "deadline expires before polling"
                    );
                    assert!(out.catalog.is_empty(), "no partial catalog on expiry");
                    assert_eq!(
                        (waiting, out.calls),
                        (1, 2),
                        "one launch, no poll after expiry"
                    );
                }
                4 => {
                    assert_eq!(
                        out.terminal, "failed:rate-limited",
                        "exhausted 429 retries fail"
                    );
                    assert!(
                        out.catalog.is_empty(),
                        "no partial catalog on rate limiting"
                    );
                    assert_eq!(
                        out.steps.iter().filter(|s| s.delay == 1).count(),
                        2,
                        "exactly two 1s retry backoffs"
                    );
                    assert_eq!(
                        (fetching, out.calls),
                        (1, 6),
                        "fetching after poll, bounded calls"
                    );
                }
                _ => {
                    assert_eq!(out.terminal, "failed:decode", "repeated page token fails");
                    assert!(
                        out.catalog.is_empty(),
                        "no partial catalog on repeated page"
                    );
                    assert_eq!((fetching, out.calls), (1, 5), "fails on the repeated page");
                }
            }
        },
    )
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Debug, Deserialize)]
struct GifPanelStepOut {
    status: String,
    query: String,
    generation: u64,
    frames: u64,
    shown: bool,
    now_ms: u64,
    issued_now: bool,
    cache_hit: bool,
    accepted: bool,
    issued_count: u64,
    req_generation: u64,
    req_query: String,
    req_page: u64,
    #[serde(default)]
    visible: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct GifPanelOut {
    steps: Vec<GifPanelStepOut>,
}

fn gif_panel_titles(query: &str) -> Vec<String> {
    let slugs = match query {
        "cats" => ["synthetic-cat-1", "synthetic-cat-2"],
        "dogs" => ["synthetic-dog-1", "synthetic-dog-2"],
        _ => ["synthetic-trend-1", "synthetic-trend-2"],
    };
    slugs.iter().map(|s| format!("Title {s}")).collect()
}

// Generated instruction sequences over the real GIF panel/grid:
// each step is checked against the previous reported public
// state (status, query, generation, visible titles, clock). A
// witnessed fetch+deliver segment is spliced in at a generated
// cut so a successful visible result is always exercised.
#[tear_pbt::test]
fn blood_gif_panel_driver_sequences() {
    let sequence = gens::tuple((
        gens::bool(),
        gens::vec(gens::usize_range(0..=11usize), 3..=8usize),
        gens::usize_range(0..=8usize),
    ));
    property(sequence, |_cx, (has_key, ops, cut)| {
        let cut = cut % (ops.len() + 1);
        let witness: [(usize, u8); 6] = [(11, 0), (0, 0), (2, 0), (6, 0), (8, 0), (9, 1)];
        let mut steps: Vec<(usize, u8)> = ops[..cut].iter().map(|&op| (op, 0u8)).collect();
        steps.extend(witness);
        steps.extend(ops[cut..].iter().map(|&op| (op, 0u8)));
        let sent: Vec<serde_json::Value> = steps
            .iter()
            .map(|&(op, _)| serde_json::json!({"op": op}))
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: GifPanelOut = d
            .request(serde_json::json!({"event": "gif-panel", "has_key": has_key, "steps": sent}))
            .expect("gif-panel request");
        assert_eq!(out.steps.len(), steps.len());
        let (mut p_status, mut p_query, mut p_gen, mut p_frames, mut p_shown, mut p_now) = (
            if has_key { "loading" } else { "missing-key" },
            "",
            1u64,
            0u64,
            true,
            0u64,
        );
        let mut p_visible: Vec<String> = Vec::new();
        let mut p_issued = 0u64;
        let mut basis = 0u64;
        let mut opened_once = false;
        let mut outstanding: Option<(u64, String, u64)> = None;
        for ((op, tag), r) in steps.iter().zip(&out.steps) {
            assert!(
                ["missing-key", "loading", "ready", "failed"].contains(&r.status.as_str()),
                "known grid status"
            );
            assert!(r.frames <= 1, "at most the gif frame is pushed");
            assert!(r.generation >= 1, "generation starts at one");
            assert!(["", "cats", "dogs"].contains(&r.query.as_str()), "known query");
            if !has_key {
                assert_eq!(r.status.as_str(), "missing-key", "no key shows the missing-key state");
                assert_eq!((r.issued_count, r.issued_now, r.cache_hit), (0, false, false), "no network without a key");
            }
            match *op {
                0 => {
                    if opened_once && p_shown && has_key {
                        assert_eq!(r.generation, p_gen + 1, "reopen replaces the generation");
                    } else {
                        assert_eq!(r.generation, p_gen, "first open keeps the generation");
                    }
                    if p_shown {
                        assert_eq!(r.frames, 1, "open while shown tops the gif frame");
                    } else {
                        assert_eq!(r.frames, p_frames, "open while hidden is refused");
                    }
                }
                1 => {
                    assert!(r.frames <= p_frames, "escape never pushes frames");
                    assert_eq!((r.generation, r.query.as_str()), (p_gen, p_query), "escape keeps grid state");
                }
                2..=4 => {
                    let target = ["cats", "dogs", ""][*op - 2];
                    if !has_key {
                        assert_eq!(r.query.as_str(), p_query, "no-key grid ignores query changes");
                    } else if p_frames > 0 {
                        assert_eq!(r.query.as_str(), target, "query syncs into the grid on its frame");
                        if target != p_query {
                            assert_eq!(r.generation, p_gen + 1, "query change replaces the generation");
                        }
                    } else {
                        assert_eq!(r.query.as_str(), p_query, "query change off-frame leaves the grid");
                    }
                }
                5..=7 => {
                    assert_eq!(r.now_ms, p_now + [100u64, 300, 1000][*op - 5], "clock advances by the injected amount");
                }
                8 => {
                    if p_frames == 0 {
                        assert!(!r.issued_now && !r.cache_hit, "offscreen tick issues and repaints nothing");
                    }
                    if r.issued_now {
                        assert_eq!((r.req_page, r.req_query.as_str(), r.req_generation), (1, r.query.as_str(), r.generation), "issued request facts match the grid");
                        if !r.query.is_empty() {
                            assert!(r.now_ms >= basis + 300, "no search before the debounce window");
                        }
                        assert_eq!(r.issued_count, p_issued + 1, "issue increments the request count");
                    } else {
                        assert_eq!(r.issued_count, p_issued, "idle tick issues nothing");
                        if !r.cache_hit {
                            assert_eq!(r.visible, p_visible, "idle tick leaves visible contents");
                        }
                    }
                }
                9 | 10 => {
                    let expect_accept = matches!(&outstanding, Some((g, q, page)) if *g == p_gen && q == p_query && *page == 1);
                    assert_eq!(r.accepted, expect_accept, "only the current issued page is accepted");
                    if !r.accepted {
                        assert_eq!(r.visible, p_visible, "stale reply never changes visible contents");
                        assert_eq!(r.status.as_str(), p_status, "stale reply never changes status");
                    } else if *op == 9 {
                        assert_eq!(r.status.as_str(), "ready", "successful page becomes ready");
                        let want_q = outstanding.as_ref().map(|(_, q, _)| q.clone()).unwrap_or_default();
                        if p_frames > 0 {
                            assert_eq!(r.visible, gif_panel_titles(&want_q), "successful visible result");
                        } else {
                            assert_eq!(r.visible, p_visible, "accepted reply off-frame does not repaint");
                        }
                    } else {
                        assert_eq!(r.status.as_str(), "failed", "failed page becomes failed");
                        if p_frames > 0 {
                            assert_eq!(r.visible.len(), 1, "failed page shows one error item");
                        } else {
                            assert_eq!(r.visible, p_visible, "accepted failure off-frame does not repaint");
                        }
                    }
                    if *tag == 1 && has_key {
                        assert!(r.accepted && r.visible == gif_panel_titles("cats"), "witness: issued page delivered visibly");
                    }
                }
                _ => assert!(r.shown, "ensure-visible leaves the launcher shown"),
            }
            if r.issued_now {
                outstanding = Some((r.req_generation, r.req_query.clone(), r.req_page));
            }
            if *op == 9 || *op == 10 {
                outstanding = None;
            }
            if r.query != p_query || r.generation != p_gen {
                basis = r.now_ms;
            }
            if r.frames > 0 {
                opened_once = true;
            }
            p_status = &r.status;
            p_query = &r.query;
            p_gen = r.generation;
            p_frames = r.frames;
            p_shown = r.shown;
            p_now = r.now_ms;
            p_visible.clone_from(&r.visible);
            p_issued = r.issued_count;
        }
        if has_key {
            assert!(opened_once || steps.iter().all(|&(op, _)| op != 0), "witness opened the gif frame");
        }
    })
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Debug, Deserialize)]
struct GifAnimStepOut {
    frame: u64,
    has_deadline: bool,
    deadline: u64,
    elapsed: u64,
}

#[derive(Debug, Deserialize)]
struct GifAnimOut {
    steps: Vec<GifAnimStepOut>,
}

// Metamorphic timing invariants over the real shared
// GifAnimation playback core, probed through the gif-anim
// driver route. No frame/deadline arithmetic is recomputed:
// deadlines reported by the driver are the oracle for boundary
// probes, and equal elapsed values reached by different advance
// partitions (pause gaps, jumps, resets) must agree.
#[tear_pbt::test]
fn blood_gif_anim_driver_timing() {
    let sequence = gens::tuple((
        gens::vec(gens::usize_range(0..=4usize), 1..=4usize),
        gens::usize_range(0..=3usize),
        gens::vec(gens::usize_range(0..=6usize), 3..=8usize),
        gens::usize_range(0..=8usize),
    ));
    property(sequence, |_cx, (picks, plays_code, ops, cut)| {
        let delays: Vec<u64> = picks
            .iter()
            .map(|&p| [10u64, 11, 50, 100, 200][p])
            .collect();
        let cut = cut % (ops.len() + 1);
        let mut steps: Vec<usize> = ops[..cut].to_vec();
        steps.extend([6usize, 5]);
        steps.extend(ops[cut..].iter().copied());
        let sent: Vec<serde_json::Value> = steps
            .iter()
            .map(|&op| serde_json::json!({"op": op}))
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: GifAnimOut = d
            .request(serde_json::json!({
                "event": "gif-anim", "delays": delays, "plays_code": plays_code, "steps": sent,
            }))
            .expect("gif-anim request");
        assert_eq!(out.steps.len(), steps.len());
        let last_idx = delays.len() as u64 - 1;
        let mut seen: std::collections::HashMap<u64, (u64, bool, u64)> =
            std::collections::HashMap::new();
        let (mut p_elapsed, mut p_frame, mut p_deadline, mut p_op) =
            (0u64, 0u64, None::<u64>, usize::MAX);
        let mut terminal = false;
        for (op, r) in steps.iter().zip(&out.steps) {
            if *op == 0 {
                assert_eq!(r.elapsed, 0, "reset returns elapsed to zero");
                seen.clear();
                terminal = false;
            } else {
                assert!(
                    r.elapsed >= p_elapsed,
                    "elapsed never runs backwards within a segment"
                );
            }
            assert!(
                r.frame < delays.len() as u64,
                "frame index within the animation"
            );
            if r.has_deadline {
                assert!(
                    r.deadline > r.elapsed,
                    "next deadline is strictly in the future"
                );
            }
            if delays.len() == 1 {
                assert_eq!(
                    (r.frame, r.has_deadline),
                    (0, false),
                    "single frame is a still"
                );
            }
            if terminal {
                assert_eq!(
                    (r.frame, r.has_deadline),
                    (last_idx, false),
                    "finite exhaustion is sticky"
                );
            }
            if !r.has_deadline && plays_code > 0 && delays.len() > 1 {
                assert_eq!(
                    r.frame, last_idx,
                    "finite exhaustion rests on the last frame"
                );
            }
            if *op == 5
                && p_op == 6
                && let Some(d) = p_deadline
            {
                assert_eq!(
                    r.elapsed, d,
                    "deadline probe lands on the reported deadline"
                );
                if r.has_deadline {
                    assert_ne!(r.frame, p_frame, "frame changes exactly at the deadline");
                } else {
                    assert_eq!(r.frame, last_idx, "final deadline rests on the last frame");
                }
            }
            match seen.get(&r.elapsed) {
                Some(&prev) => assert_eq!(
                    (r.frame, r.has_deadline, r.deadline),
                    prev,
                    "same elapsed agrees across partitions and pause gaps"
                ),
                None => {
                    seen.insert(r.elapsed, (r.frame, r.has_deadline, r.deadline));
                }
            }
            if !r.has_deadline && plays_code > 0 {
                terminal = true;
            }
            p_elapsed = r.elapsed;
            p_frame = r.frame;
            p_deadline = if r.has_deadline {
                Some(r.deadline)
            } else {
                None
            };
            p_op = *op;
        }
    })
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
