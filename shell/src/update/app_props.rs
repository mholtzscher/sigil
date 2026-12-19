//! Tear sequence properties for the update state machine and root items.
use super::*;
use crate::update::test_support;
use rune::{App, Env, Runtime};
use std::fs;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn retry_after_failure_streaks() {
    property(
        gens::vec(gens::usize_range(1..=12), 1..=5),
        |cx, streaks| {
            let mut u = Updates::new(true);
            for count in streaks {
                let mut previous = 0;
                for _ in 0..count {
                    let (delay, hud) = u.finished(Err("offline".into()));
                    assert!(hud.is_none());
                    assert!((60..=3600).contains(&delay));
                    if previous == 0 {
                        assert_eq!(delay, 60);
                    } else if previous < 3600 {
                        assert!(delay > previous);
                    }
                    if delay == 3600 {
                        cx.collect("capped");
                    }
                    previous = delay;
                }
                u.finished(Ok(Outcome::Unchanged));
                assert_eq!(u.retry, 60);
            }
        },
    )
    .cover("capped", 5.)
    .check();
}

type Job = Box<dyn FnOnce() + Send>;

fn fixture(login: Option<bool>) -> (Runtime<Shell>, Receiver<Job>) {
    let mut rt = App::new(crate::spec())
        .with_state(Shell::new(
            None,
            vec![Arc::new(crate::streamer::Sigil)],
            vec![],
        ))
        .headless_runtime(crate::SIZE, Env::new(true, 1.));
    rt.frame(0.);
    let s = &mut rt.state;
    s.login.enabled = login;
    s.updates.enabled = true;
    s.updates.settings.check = true;
    s.updates.fetch = Fetch {
        feed: |_, _| Ok(FeedResponse::Missing),
        artifact: |_| panic!("artifact requested without a receipt"),
    };
    s.publish_sigil();
    let (send, jobs) = mpsc::channel();
    s.workers.deferred.set(send).unwrap();
    (rt, jobs)
}

fn newer(patch: u64) -> Version {
    Version::new(running_version().major + 1, 0, patch)
}

fn body(channel: Channel, version: Version) -> FeedResponse {
    let mut feed = test_support::manifest();
    feed["channel"] = match channel {
        Channel::Stable => "stable",
        Channel::Dev => "dev",
    }
    .into();
    feed["release"]["version"] = version.to_string().into();
    feed["release"]["targets"]["macos-arm64"] =
        feed["release"]["targets"][test_support::KEY].clone();
    FeedResponse::Body(feed.to_string().into_bytes(), Some("tag".into()))
}

fn collect(rt: &mut Runtime<Shell>) {
    rt.update(|s, tx| {
        s.collect_updates(tx);
    });
}

fn catalog(s: &Shell) {
    // Empty searches are limited to scored items. Only Quit lacks an "a".
    assert!(
        s.registry.search_job(
            sigil_core::Query::new("exit"),
            crate::fixture::scores(),
            100
        )()
        .iter()
        .any(|hit| hit.data.title == "Quit Sigil")
    );
    let hits = s
        .registry
        .search_job(sigil_core::Query::new("a"), crate::fixture::scores(), 100)();
    let mut titles = hits
        .iter()
        .map(|h| h.data.title.to_string())
        .collect::<Vec<_>>();
    let mut expected = vec![
        "Check for Updates".to_string(),
        format!(
            "Turn Streamer Mode {}",
            if s.streamer { "Off" } else { "On" }
        ),
    ];
    if let Some(on) = s.login.enabled {
        expected.push(format!(
            "Turn Launch at Login {}",
            if on { "Off" } else { "On" }
        ));
    }
    match &s.updates.offer {
        Some(Offer::Staged { version, .. }) => {
            assert!(version.cmp_precedence(&running_version()).is_gt());
            expected.push(format!("Restart to Update Sigil (v{version})"));
        }
        Some(Offer::Available { version, .. }) => {
            assert!(version.cmp_precedence(&running_version()).is_gt());
            assert!(root(&s.workers).is_none());
            expected.push(format!("Download Sigil v{version}"));
        }
        None => {}
    }
    titles.sort();
    expected.sort();
    assert_eq!(titles, expected);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reply {
    Missing,
    Unmodified,
    Equal,
    Older,
    Available,
}

#[tear_pbt::test]
fn unreceipted_checks() {
    use Reply::*;
    if feed::current_target().is_none() {
        return;
    }
    let reply = gens::constant_from([Missing, Unmodified, Equal, Older, Available]);
    property(
        (
            gens::bool(),
            gens::vec(gens::tuple((reply, gens::bool(), gens::bool())), 1..=8),
        ),
        |cx, (login, steps)| {
            let (mut rt, jobs) = fixture(Some(login));
            for (reply, manual, dev) in steps {
                cx.collect(format!("{reply:?}"));
                let s = &mut rt.state;
                s.hud = None;
                s.updates.settings.channel = if dev { Channel::Dev } else { Channel::Stable };
                s.updates.settings.check = false;
                s.updates.fetch.feed = match reply {
                    Missing => |_, _| Ok(FeedResponse::Missing),
                    Unmodified => |_, _| Ok(FeedResponse::NotModified),
                    Equal => |c, _| Ok(body(c, running_version())),
                    Older => |c, _| Ok(body(c, Version::new(0, 0, 0))),
                    Available => |c, _| Ok(body(c, newer(1))),
                };
                let prior = s.updates.offer.is_some();
                rt.update(|s, tx| s.check_updates(false, tx));
                assert!(jobs.try_recv().is_err());
                rt.state.updates.settings.check = !manual;
                rt.update(move |s, tx| s.check_updates(manual, tx));
                std::thread::spawn(jobs.try_recv().unwrap()).join().unwrap();
                collect(&mut rt);
                let s = &rt.state;
                assert!(matches!(s.updates.phase, Phase::Idle));
                assert_eq!(s.hud.is_some(), manual);
                assert_eq!(
                    matches!(s.updates.offer, Some(Offer::Available { .. })),
                    match reply {
                        Available => true,
                        Unmodified => prior,
                        _ => false,
                    }
                );
                assert!(!s.workers.cache_dir().exists());
                catalog(s);
                if !manual {
                    drop(jobs.try_recv().unwrap());
                }
                assert!(jobs.try_recv().is_err());
            }
        },
    )
    .cover("Available", 2.)
    .check();
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Due,
    Manual,
    Toggle,
    Switch,
    Stage,
    DownloadError,
    VerificationError,
    Missing,
    Restart,
    DeleteThenRestart,
    RestartOk,
    Quit,
}

fn event(rt: &mut Runtime<Shell>, event: Event) {
    rt.state.updates.send.send(event).unwrap();
    collect(rt);
}

#[tear_pbt::test]
fn update_sequence() {
    use Step::*;
    let step = gens::constant_from([
        Due,
        Manual,
        Manual,
        Toggle,
        Switch,
        Stage,
        Stage,
        DownloadError,
        VerificationError,
        Missing,
        Restart,
        DeleteThenRestart,
        RestartOk,
        Quit,
    ]);
    property(
        (
            gens::constant_from([None, Some(true), Some(false)]),
            gens::vec(step, 1..=22),
        ),
        |cx, (login, steps)| {
            let (mut rt, jobs) = fixture(login);
            let mut pending = None;
            let mut manual = false;
            let mut stage_number = 0;
            catalog(&rt.state);
            for step in steps {
                let id = rt.state.updates.generation;
                rt.state.hud = None;
                match step {
                    Due | Manual => {
                        if step == Manual {
                            manual = true;
                            rt.update(|s, tx| s.check_updates(true, tx));
                        } else {
                            rt.update(|s, tx| s.check_updates(false, tx));
                        }
                        if pending.is_none() {
                            pending = Some(jobs.try_recv().unwrap());
                        } else {
                            cx.collect("coalesced");
                        }
                        assert!(matches!(rt.state.updates.phase, Phase::Checking));
                        assert!(rt.state.hud.is_none());
                    }
                    Toggle => {
                        assert!(rt.state.toggle_streamer().is_none());
                        // Drain the root search queued by the toggle before checking for unexpected workers.
                        std::thread::spawn(jobs.try_recv().unwrap()).join().unwrap();
                    }
                    Switch => {
                        let mut settings = rt.state.updates.settings;
                        settings.channel = match settings.channel {
                            Channel::Stable => Channel::Dev,
                            Channel::Dev => Channel::Stable,
                        };
                        if rt.state.updates.offer.is_none() {
                            rt.state.updates.etag = Some("old".into());
                        }
                        if pending.is_some() {
                            event(&mut rt, Event::Downloading(id, newer(1)));
                            rt.state.hud = None;
                        }
                        rt.state.apply_update_settings(settings);
                        assert!(rt.state.updates.offer.is_none());
                        assert!(rt.state.updates.etag.is_none());
                        assert_eq!(rt.state.updates.scheduled_delay, Some(10));
                        catalog(&rt.state);
                        rt.state.updates.fetch.feed = match settings.channel {
                            Channel::Stable => |channel, tag| {
                                assert_eq!((channel, tag), (Channel::Stable, None));
                                Ok(FeedResponse::Missing)
                            },
                            Channel::Dev => |channel, tag| {
                                assert_eq!((channel, tag), (Channel::Dev, None));
                                Ok(FeedResponse::Missing)
                            },
                        };
                        std::thread::spawn(jobs.try_recv().unwrap()).join().unwrap();
                        collect(&mut rt);
                        if let Some(old) = pending.take() {
                            assert!(jobs.try_recv().is_err(), "overlapping checks");
                            drop(old);
                            event(&mut rt, Event::Done(id, Ok(Outcome::New(Offer::Staged {
                                version: newer(1),
                                staged: "superseded".into(),
                            }))));
                            assert!(rt.state.updates.offer.is_none());
                            assert!(rt.state.hud.is_none());
                        }
                        assert!(matches!(rt.state.updates.phase, Phase::Checking));
                        std::thread::spawn(jobs.try_recv().unwrap()).join().unwrap();
                        collect(&mut rt);
                        assert!(matches!(rt.state.updates.phase, Phase::Idle));
                        drop(jobs.try_recv().unwrap());
                        manual = false;
                    }
                    Stage | DownloadError | VerificationError | Missing => {
                        let Some(job) = pending.take() else { continue };
                        let previous = rt.state.updates.offer.is_some();
                        if step == Missing {
                            std::thread::spawn(job).join().unwrap();
                            collect(&mut rt);
                            assert!(rt.state.updates.offer.is_none());
                        } else {
                            // A fixture has no installation receipt. Deliver the installer-only
                            // worker results at the same channel boundary as a real check.
                            drop(job);
                            stage_number += 1;
                            let version = newer(stage_number);
                            let result = match step {
                                Stage => {
                                    cx.collect("staged");
                                    let staged = rt
                                        .state
                                        .workers
                                        .sandbox
                                        .as_ref()
                                        .unwrap()
                                        .path()
                                        .join(version.to_string());
                                    fs::write(&staged, b"stage").unwrap();
                                    Ok(Outcome::New(Offer::Staged { version, staged }))
                                }
                                DownloadError => Err("download failed".into()),
                                VerificationError => Err("verification failed".into()),
                                _ => unreachable!(),
                            };
                            event(&mut rt, Event::Done(id, result));
                            if step == Stage {
                                assert!(matches!(
                                    &rt.state.updates.offer,
                                    Some(Offer::Staged { version, .. }) if version == &newer(stage_number)
                                ));
                            }
                        }
                        let failed = matches!(step, DownloadError | VerificationError);
                        if failed {
                            assert!(matches!(rt.state.updates.phase, Phase::Failed));
                            assert_eq!(rt.state.updates.offer.is_some(), previous);
                        } else {
                            assert_eq!(rt.state.updates.retry, 60);
                            assert!(matches!(rt.state.updates.phase, Phase::Idle));
                        }
                        assert_eq!(rt.state.hud.is_some(), manual || step == Stage);
                        manual = false;
                        drop(jobs.try_recv().unwrap()); // next timer; Due controls delivery
                    }
                    Restart | DeleteThenRestart | RestartOk => {
                        let Some(Offer::Staged { staged, .. }) = &rt.state.updates.offer else {
                            rt.state.restart_to_update();
                            assert!(jobs.try_recv().is_err());
                            continue;
                        };
                        if step == DeleteThenRestart {
                            fs::remove_file(staged).unwrap();
                        }
                        rt.state.restart_to_update();
                        assert!(matches!(rt.state.updates.phase, Phase::Restarting));
                        assert!(rt.state.updates.offer.is_none());
                        catalog(&rt.state);
                        let install = jobs.try_recv().unwrap();
                        rt.state.restart_to_update();
                        rt.update(|s, tx| s.check_updates(true, tx));
                        assert!(jobs.try_recv().is_err());
                        if let Some(job) = pending.take() {
                            std::thread::spawn(job).join().unwrap();
                            collect(&mut rt);
                            assert!(matches!(rt.state.updates.phase, Phase::Restarting));
                            assert!(rt.state.hud.is_none());
                        }
                        manual = false;
                        if step == RestartOk {
                            drop(install);
                            event(&mut rt, Event::Restarted(Ok(())));
                            rt.frame(0.);
                            assert_eq!(rt.take_shell_request(), Some(rune::Shell::Quit));
                            cx.collect("restarted");
                            break;
                        }
                        if step == DeleteThenRestart {
                            // Without a receipt the real installer fails before opening the file.
                            // Deliver the missing-file error an eligible install would return.
                            drop(install);
                            event(
                                &mut rt,
                                Event::Restarted(Err(io::ErrorKind::NotFound.into())),
                            );
                        } else {
                            std::thread::spawn(install).join().unwrap();
                            collect(&mut rt);
                        }
                        assert!(matches!(rt.state.updates.phase, Phase::Idle));
                        assert!(rt.state.updates.offer.is_none());
                        assert!(
                            rt.state
                                .hud
                                .as_ref()
                                .unwrap()
                                .message
                                .starts_with("Update failed:")
                        );
                        drop(jobs.try_recv().unwrap());
                        cx.collect("failed restart");
                    }
                    Quit => {
                        rt.update(|s, tx| s.install_on_quit(tx));
                        assert!(rt.state.updates.offer.is_none());
                        assert!(jobs.try_recv().is_err());
                        break;
                    }
                }
                assert!(rt.take_shell_request().is_none());
                assert!(jobs.try_recv().is_err(), "unexpected worker");
                assert!((60..=3600).contains(&rt.state.updates.retry));
                catalog(&rt.state);
            }
        },
    )
    .slow_case_ms(Some(5_000))
    .total_generation_timeout_ms(Some(60_000))
    .cover("coalesced", 2.)
    .cover("staged", 2.)
    .cover("failed restart", 0.2)
    .cover("restarted", 0.1)
    .check();
}

#[tear_pbt::test]
fn one_hud_per_manual_download() {
    property(
        gens::constant_from(["current", "available", "ready", "error", "download error"]),
        |_, case| {
            let (mut rt, jobs) = fixture(None);
            rt.update(|s, tx| s.check_updates(true, tx));
            drop(jobs.try_recv().unwrap());
            let id = rt.state.updates.generation;
            let version = newer(1);
            let mut expected = Vec::new();
            let mut messages = Vec::new();
            assert!(rt.state.hud.is_none());
            if matches!(case, "ready" | "download error") {
                event(&mut rt, Event::Downloading(id, version.clone()));
                expected.push(format!("Downloading Sigil v{version}…"));
                messages.extend(rt.state.hud.take().map(|hud| hud.message));
            }
            let result = match case {
                "current" => {
                    expected.push(format!("Sigil v{} is up to date", running_version()));
                    Ok(Outcome::Current(None))
                }
                "available" => {
                    expected.push(format!("Download Sigil v{version}"));
                    Ok(Outcome::New(Offer::Available {
                        version,
                        notes_url: "https://example.org".into(),
                        published_at: String::new(),
                    }))
                }
                "ready" => {
                    expected.push(format!("Sigil v{version} is ready — restart to update"));
                    Ok(Outcome::New(Offer::Staged {
                        version,
                        staged: "missing".into(),
                    }))
                }
                _ => {
                    expected.push("Update failed: offline".into());
                    Err("offline".into())
                }
            };
            event(&mut rt, Event::Done(id, result));
            messages.extend(rt.state.hud.take().map(|hud| hud.message));
            collect(&mut rt);
            assert!(rt.state.hud.is_none());
            assert_eq!(messages, expected);
        },
    )
    .check();
}

#[tear_pbt::test]
fn failed_restart_does_not_overlap_checks() {
    property(gens::bool(), |_, manual| {
        let (mut rt, jobs) = fixture(None);
        rt.state.updates.settings.check = false;
        let id = rt.state.updates.generation;
        event(
            &mut rt,
            Event::Done(
                id,
                Ok(Outcome::New(Offer::Staged {
                    version: newer(1),
                    staged: "missing".into(),
                })),
            ),
        );
        rt.state.updates.settings.check = true;
        // Fetch is a function pointer. Keep the gates local to this worker so
        // parallel test cases and replays have independent rendezvous.
        thread_local! {
            static GATES: std::cell::OnceCell<(Sender<()>, Receiver<()>)> = const { std::cell::OnceCell::new() };
        }
        rt.state.updates.fetch.feed = |_, _| {
            GATES.with(|gates| {
                let (started, release) = gates.get().unwrap();
                started.send(()).unwrap();
                release.recv().unwrap();
            });
            Ok(FeedResponse::Missing)
        };
        rt.update(move |s, tx| s.check_updates(manual, tx));
        let checking = jobs.try_recv().unwrap();
        let (started, entered) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            GATES.with(|gates| gates.set((started, blocked)).unwrap());
            checking();
        });
        entered.recv().unwrap();
        rt.state.restart_to_update();
        let restart = jobs.try_recv().unwrap();
        std::thread::spawn(restart).join().unwrap();
        collect(&mut rt);
        assert!(rt.take_shell_request().is_none());
        let timer = jobs.try_recv().unwrap();
        std::thread::spawn(timer).join().unwrap();
        collect(&mut rt);
        let another = jobs.try_recv().ok();
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(
            another.is_none(),
            "retry started before superseded check finished"
        );
        collect(&mut rt);
        assert!(matches!(rt.state.updates.phase, Phase::Checking));
        assert!(
            jobs.try_recv().is_ok(),
            "retry lost after the first check finished"
        );
        assert!(jobs.try_recv().is_err());
    })
    .check();
}

#[test]
fn live_automatic_checks() {
    for enable_during_check in [false, true] {
        let (mut rt, jobs) = fixture(None);
        let on = rt.state.updates.settings;
        let off = UpdateSettings { check: false, ..on };
        rt.state.start_updates();
        let stale = jobs.try_recv().unwrap();
        rt.state.apply_update_settings(off);
        std::thread::spawn(stale).join().unwrap();
        collect(&mut rt);
        assert!(jobs.try_recv().is_err());
        assert_eq!(rt.state.updates.scheduled_delay, None);

        rt.update(|s, tx| s.check_updates(true, tx));
        let manual = jobs.try_recv().unwrap();
        if enable_during_check {
            rt.state.apply_update_settings(on);
        }
        std::thread::spawn(manual).join().unwrap();
        collect(&mut rt);
        assert!(rt.state.hud.is_some());
        if !enable_during_check {
            assert!(jobs.try_recv().is_err());
            rt.state.apply_update_settings(on);
        }
        rt.state.apply_update_settings(on);
        assert_eq!(rt.state.updates.scheduled_delay, Some(10));
        let timer = jobs.try_recv().unwrap();
        assert!(jobs.try_recv().is_err());
        std::thread::spawn(timer).join().unwrap();
        collect(&mut rt);
        let automatic = jobs.try_recv().unwrap();
        rt.state.apply_update_settings(off);
        std::thread::spawn(automatic).join().unwrap();
        collect(&mut rt);
        assert!(matches!(rt.state.updates.phase, Phase::Idle));
        assert!(jobs.try_recv().is_err());
    }
}
