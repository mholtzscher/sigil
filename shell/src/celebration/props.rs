//! Stateful lifecycle property for the live celebration overlay: real view+poll
//! headlessly; a launcher-registered handle queues Show/Hide (compared typed).
use super::*;
use rune::{AppSpec, Env};
use tear_pbt::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Start(Kind),
    Advance(f64),
    ToExpiry(f64),
    ToggleReduced,
}

#[tear_pbt::test]
fn lifecycle() {
    use Step::*;
    let step = gens::one_of([
        gens::constant_from(Kind::ALL).map(Start),
        gens::constant_from([0., 0.1, 0.37, 1., 2.6]).map(Advance),
        gens::constant_from([-TICK_DT, 0., 0.5]).map(ToExpiry),
        gens::constant_from([ToggleReduced]),
    ]);
    property(
        (gens::vec(step, 1..=10), gens::bool()),
        |_cx, (steps, start_reduced)| {
            let mut host = crate::launcher();
            let handle = Celebration::install(&mut host);
            let mut spec = AppSpec::new(
                "celebration-probe",
                (320., 240.),
                Celebration::default,
                Celebration::view,
            );
            spec.poll = Some(Celebration::poll);
            let mut rt = App::new(spec).headless_runtime((320., 240.), Env::new(true, 1.));
            let mut reduced = start_reduced;
            rt.core_mut().set_system_reduced_motion(reduced);
            rt.frame(0.);
            let core = &handle.shared.core;
            let take = || core.requests.lock().unwrap().visibility.take();
            handle.show();
            let show = take().expect("show queued");
            handle.hide();
            let hide = take().expect("hide queued");
            // Live expectation; start sampled from the runtime clock at begin,
            // never state.started. Prefix restarts Spell at 2.6s and crosses its old deadline.
            let mut live: Option<(Kind, f64, f64)> = None;
            for step in [
                Start(Kind::Spell),
                Advance(2.6),
                Start(Kind::Spell),
                Advance(1.),
            ]
            .into_iter()
            .chain(steps)
            {
                let mut just_started = false;
                match step {
                    Start(kind) => {
                        just_started = true;
                        let mut at = 0.;
                        rt.update(|c, tx| {
                            at = tx.clock();
                            c.begin(kind, handle.clone(), tx);
                        });
                        live = Some((kind, at, at + kind.duration()));
                        handle.show();
                        rt.frame(0.);
                    }
                    Advance(dt) => _ = rt.frame(dt),
                    ToExpiry(off) => {
                        if let Some((_, _, deadline)) = live {
                            let target = deadline + off;
                            for _ in 0..8 {
                                if rt.clock() >= target {
                                    break;
                                }
                                rt.frame(target - rt.clock());
                            }
                            assert!(rt.clock() >= target - 1e-9, "reached expiry target");
                        }
                    }
                    ToggleReduced => {
                        reduced = !reduced;
                        rt.core_mut().set_system_reduced_motion(reduced);
                        rt.frame(0.);
                    }
                }
                let vis = take();
                let clock = rt.clock();
                match live {
                    Some((kind, at, deadline)) => {
                        let c = &rt.state;
                        if c.kind.is_none() {
                            assert!(clock >= deadline - 1e-9, "expected deadline expires");
                            assert!(c.handle.is_none() && c.elapsed == 0., "dismissed clears");
                            assert_eq!(vis, Some(hide), "dismissal queues hide");
                            live = None;
                        } else {
                            assert!(clock < deadline, "live before deadline");
                            assert_eq!(c.kind, Some(kind), "live kind");
                            assert_eq!(c.started, at, "live start is sampled restart");
                            assert_eq!(c.deadline, deadline, "live deadline");
                            assert!(
                                (f64::from(c.elapsed) - (clock - at)).abs() < 1e-5,
                                "elapsed matches clock"
                            );
                            assert_eq!(c.reduced.get(), reduced, "view reduced matches");
                            assert!(c.handle.is_some(), "live has handle");
                            assert_eq!(vis, just_started.then_some(show), "live visibility");
                        }
                    }
                    None => {
                        let c = &rt.state;
                        assert_eq!(c.kind, None, "idle kind");
                        assert!(c.handle.is_none() && c.elapsed == 0., "idle clears");
                        assert_eq!(vis, None, "idle queues nothing");
                    }
                }
                let mut awake = false;
                rt.update(|c, tx| awake = c.poll(tx.clock(), tx));
                let c = &rt.state;
                assert!(
                    awake == (c.kind.is_some() && !c.reduced.get()),
                    "poll ticks only live animated"
                );
            }
        },
    )
    .runs(40)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
