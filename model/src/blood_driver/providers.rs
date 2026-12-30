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
