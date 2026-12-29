//! D3 A4: generated bindings sequences vs the real driver (fake host),
//! checked step-by-step against adjacent responses.
use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;

const OWNERS: [&str; 3] = ["", "p/one", "p/two"];
const IN: [&str; 6] = [
    "ctrl+x",
    "ctrl+y",
    "alt+space",
    "CONTROL+X",
    "option+space",
    "",
];
const SPEC_CANON: [&str; 6] = ["ctrl+x", "ctrl+y", "alt+space", "ctrl+x", "alt+space", ""];
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Live {
    owner: String,
    spec: String,
    id: u32,
}
#[derive(Clone, Debug, Deserialize)]
struct StepOut {
    accepted: bool,
    error: Option<String>,
    live: Vec<Live>,
    calls: Vec<String>,
    host_live: u64,
    prior_routes: bool,
}
#[derive(Deserialize)]
struct Out {
    results: Vec<StepOut>,
}
fn cid(call: &str) -> u32 {
    call.split_whitespace().nth(1).unwrap().parse().unwrap()
}
fn kinds(calls: &[String]) -> Vec<(bool, u32)> {
    calls
        .iter()
        .map(|c| (c.starts_with("bind "), cid(c)))
        .collect()
}
#[tear_pbt::test]
fn blood_driver_bindings_sequences() {
    let sequence = gens::vec(
        gens::tuple((
            gens::usize_range(0..=2usize),
            gens::usize_range(0..=5usize),
            gens::bool(),
            gens::bool(),
        )),
        1..=6usize,
    );
    property(sequence, |_cx, steps| {
        let sent: Vec<Value> = steps
            .iter()
            .map(|&(oi, si, refuse, fail)| {
                serde_json::json!({"owner": OWNERS[oi], "spec": IN[si],
                    "refuse": refuse, "fail_release": fail})
            })
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: Out = d
            .request(serde_json::json!({"event": "bindings", "bindings": sent}))
            .expect("bindings request");
        assert_eq!(out.results.len(), steps.len());
        let (mut prev, mut retired, mut max_bind) = (Vec::<Live>::new(), Vec::<u32>::new(), 0u32);
        for (&(oi, si, refuse, fail), r) in steps.iter().zip(&out.results) {
            let (owner, canon) = (OWNERS[oi], SPEC_CANON[si]);
            assert_eq!(r.host_live as usize, r.live.len());
            assert_eq!(r.accepted, r.error.is_none());
            assert!(r.live.iter().all(|l| l.id >= 1 && !retired.contains(&l.id)));
            let uniq = r.live.iter().enumerate().all(|(i, l)| {
                r.live[..i]
                    .iter()
                    .all(|p| p.owner != l.owner && p.spec != l.spec && p.id != l.id)
            });
            assert!(uniq);
            let prior = prev.iter().find(|l| l.owner == owner);
            let prior_id = prior.map_or(0, |p| p.id);
            assert_eq!(
                r.prior_routes,
                prior_id != 0 && r.live.iter().any(|l| l.id == prior_id)
            );
            for c in &r.calls {
                if c.starts_with("bind ") {
                    let id = cid(c);
                    assert!(id > max_bind, "bind ids fresh and monotonic");
                    max_bind = id;
                }
            }
            let k = kinds(&r.calls);
            let collision = prev.iter().any(|l| l.owner != owner && l.spec == canon);
            if canon.is_empty() {
                match prior {
                    None => assert_eq!((r.accepted, k.is_empty(), &r.live), (true, true, &prev)),
                    Some(p) if fail => {
                        assert_eq!(
                            (r.accepted, r.error.as_deref()),
                            (false, Some("Could not unregister shortcut"))
                        );
                        assert_eq!((k, &r.live), (vec![(false, p.id)], &prev));
                    }
                    Some(p) => {
                        let want: Vec<Live> =
                            prev.iter().filter(|l| l.owner != owner).cloned().collect();
                        assert_eq!((r.accepted, k, &r.live), (true, vec![(false, p.id)], &want));
                    }
                }
            } else if prior.is_some_and(|p| p.spec == canon) {
                assert_eq!((r.accepted, k.is_empty(), &r.live), (true, true, &prev));
            } else if refuse || collision {
                let err = format!("Could not register {canon}");
                assert_eq!(
                    (r.accepted, r.error.as_deref()),
                    (false, Some(err.as_str()))
                );
                assert_eq!((k.len(), k[0].0, &r.live), (1, true, &prev));
            } else if fail && prior.is_some() {
                let p = prior.unwrap();
                let fresh = k[0].1;
                assert_eq!(
                    (r.accepted, r.error.as_deref()),
                    (false, Some("Could not unregister shortcut"))
                );
                assert_eq!(k, vec![(true, fresh), (false, p.id), (false, fresh)]);
                assert_eq!(&r.live, &prev);
            } else {
                let fresh = k[0].1;
                let mut want = prev.clone();
                match want.iter().position(|l| l.owner == owner) {
                    Some(i) => {
                        want[i] = Live {
                            owner: owner.into(),
                            spec: canon.into(),
                            id: fresh,
                        }
                    }
                    None => want.push(Live {
                        owner: owner.into(),
                        spec: canon.into(),
                        id: fresh,
                    }),
                }
                let want_k = if prior.is_some() {
                    vec![(true, fresh), (false, prior_id)]
                } else {
                    vec![(true, fresh)]
                };
                assert_eq!(
                    (r.accepted, r.error.as_deref(), k, &r.live),
                    (true, None, want_k, &want)
                );
            }
            retired.extend(prev.iter().filter(|p| !r.live.contains(p)).map(|p| p.id));
            prev = r.live.clone();
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
