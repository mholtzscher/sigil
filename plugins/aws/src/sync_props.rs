use crate::{
    tests::{Reply, Trial, VERIFY, Work, settings},
    *,
};
use sigil_core::{Effect, Run};
use std::{fs, sync::atomic::Ordering::Relaxed};
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn suggest_prefix() {
    let cases = gens::tuple((
        gens::constant_from(["aws", "AWS", "AwS", "aWs"]),
        gens::constant_from(["prod", "Dev Ops", "abc:42", "東京"]),
        gens::constant_from(["", "  ", "\t", "\n "]),
    ));
    property(cases, |_, (prefix, term, pad)| {
        let t = Trial::new(settings());
        for text in [
            format!("{prefix} {pad}"),
            format!("{prefix}x {term}"),
            format!("x{prefix} {term}"),
            format!("{prefix}{term}"),
        ] {
            assert!(t.aws.suggest(&Query::new(&text)).is_empty());
        }
        let items = t
            .aws
            .suggest(&Query::new(&format!("{pad}{prefix} {pad}{term}{pad}")));
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].title,
            format!("Search AWS environments for {term}")
        );
        let Run::Plugin(p) = items[0].actions.primary().run.clone() else {
            panic!()
        };
        let Outcome::Push(v) = t.aws.perform(p, &t.host) else {
            panic!()
        };
        assert_eq!(v.initial_query(), term);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn take(t: &Trial, kind: &str, newest: bool) -> Option<Work> {
    let mut jobs = t.queue.jobs.lock().unwrap();
    let eligible = |w: &Work| match kind {
        "immediate" => w.delay.is_zero(),
        "timer" => !w.delay.is_zero(),
        _ => true,
    };
    let index = if newest {
        jobs.iter().rposition(eligible)
    } else {
        jobs.iter().position(eligible)
    }?;
    Some(jobs.remove(index))
}

fn scheduled(t: &Trial, serial: usize, delay: Duration) -> usize {
    let jobs = t.queue.jobs.lock().unwrap();
    let w = jobs.last().unwrap();
    assert_eq!(w.id, serial + 1);
    assert_eq!(w.delay, delay);
    w.id
}
fn verify_disk(t: &Trial) -> Option<Catalog> {
    assert_eq!(fs::read_dir(t.host.data_dir()).unwrap().count(), 0);
    let mut files = fs::read_dir(t.host.cache_dir()).unwrap();
    let file = files.next()?.unwrap();
    assert_eq!(file.file_name(), "catalog.json");
    assert!(files.next().is_none());
    let json = fs::read_to_string(file.path()).unwrap();
    for key in [
        "client_secret",
        "device_code",
        "access_token",
        "secret-marker",
        "device-marker",
        "token-marker",
    ] {
        assert!(!json.contains(key));
    }
    Some(serde_json::from_str(&json).unwrap())
}

fn completed(t: &Trial) {
    let snapshot = t.aws.0.snapshot();
    let c = snapshot.catalog.as_ref().unwrap();
    assert_eq!(snapshot.phase, SyncPhase::Idle);
    assert_eq!(c.synced_at_unix, t.now.load(Relaxed));
    assert_eq!(c.version, CATALOG_VERSION);
    let portal = t.aws.0.portal.as_ref().unwrap();
    assert_eq!(c.start_url, portal.start_url);
    assert_eq!(c.region, portal.region);
    assert_eq!(c.environments.len(), 4);
    for id in ["000000000000", "000000000001"] {
        for role in ["Role0", "Role1"] {
            assert!(
                c.environments
                    .iter()
                    .any(|e| e.account_id == id && e.role_name == role)
            );
        }
    }
    assert!(
        matches!(t.queue.effects.lock().unwrap().as_slice(),[Effect::Hud(s)] if s=="Synced 4 AWS environments")
    );
}

#[tear_pbt::test]
fn sync_sequence() {
    use Reply::*;
    let reply = || {
        gens::constant_from([
            SlowDown,
            Pending,
            Ready,
            Ready,
            Repeat,
            Endless,
            Denied,
            Expired,
            Limited,
            Unauthorized,
        ])
    };
    let steps = gens::vec(
        gens::tuple((
            gens::constant_from([
                "sync",
                "sync",
                "start",
                "immediate",
                "timer",
                "run",
                "run",
                "run",
                "cancel",
                "stop",
                "advance",
                "url",
                "region",
                "restart",
            ]),
            reply(),
            gens::bool(),
        )),
        0..=24,
    );
    property(gens::tuple((reply(), steps)), |_, (first, steps)| {
        run_sequence(first, steps)
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
fn run_sequence(first: Reply, steps: Vec<(&str, Reply, bool)>) {
    use Reply::*;
    let mut config = settings();
    let mut t = Trial::new(config.clone());
    let mut stopped = false;
    // Only one job can belong to the current sync. Leave older jobs queued across cancellations.
    let mut live = None;
    let mut disk = None;
    let begin = [
        ("sync", Ready, false),
        ("immediate", Ready, false),
        ("timer", first, false),
    ];
    for (op, response, newest) in begin.into_iter().chain(steps) {
        let before = t.aws.0.snapshot();
        let calls = t.fake.calls.load(Relaxed);
        let serial = t.queue.serial.load(Relaxed);
        let wakes = t.queue.wakes.load(Relaxed);
        let version = t.registry.catalog_version();
        t.queue.effects.lock().unwrap().clear();
        let mut expected = before.catalog.clone();
        match op {
            "sync" => {
                t.aws.0.start_sync(t.host.clone());
                if live.is_none() && !stopped {
                    live = Some(scheduled(&t, serial, Duration::ZERO));
                    assert_eq!(t.aws.0.snapshot().phase, SyncPhase::Starting);
                    assert!(t.queue.wakes.load(Relaxed) > wakes);
                } else {
                    assert_eq!(serial, t.queue.serial.load(Relaxed));
                    assert_eq!(before, t.aws.0.snapshot());
                }
            }
            "start" => {
                t.aws.start(t.host.clone());
                if !stopped {
                    t.queue.latest();
                }
                assert_eq!(calls, t.fake.calls.load(Relaxed));
                assert_eq!(before, t.aws.0.snapshot());
            }
            "restart" | "url" | "region" => {
                if op == "url" {
                    config.start_url = Some(if config.start_url == settings().start_url {
                        "https://other.awsapps.com/start".into()
                    } else {
                        settings().start_url.unwrap()
                    });
                }
                if op == "region" {
                    config.region = Some(if config.region == settings().region {
                        "eu-west-1".into()
                    } else {
                        "us-east-1".into()
                    });
                }
                t.replace(config.clone());
                assert_eq!(calls, t.fake.calls.load(Relaxed));
                live = None;
                stopped = false;
                expected = disk.clone().filter(|c: &Catalog| {
                    Some(&c.start_url) == config.start_url.as_ref()
                        && Some(&c.region) == config.region.as_ref()
                });
                assert_eq!(t.aws.0.snapshot().phase, SyncPhase::Idle);
            }
            "cancel" | "stop" => {
                if op == "stop" {
                    t.aws.stop();
                    stopped = true;
                } else {
                    t.aws.0.cancel_sync(&t.host);
                }
                if live.take().is_some() {
                    assert_eq!(t.aws.0.snapshot().phase, SyncPhase::Idle);
                }
            }
            "advance" => {
                t.now.fetch_add(if newest { 30 } else { 1 }, Relaxed);
            }
            _ => {
                if let Some(w) = take(&t, op, newest) {
                    *t.fake.reply.lock().unwrap() = response;
                    let now = t.now.load(Relaxed);
                    let accounts = t.fake.accounts.load(Relaxed);
                    (w.run)();
                    let after = t.aws.0.snapshot();
                    if Some(w.id) != live {
                        assert_eq!(before, after);
                        assert_eq!(calls, t.fake.calls.load(Relaxed));
                        assert_eq!(serial, t.queue.serial.load(Relaxed));
                        assert_eq!(version, t.registry.catalog_version());
                        assert_eq!(wakes, t.queue.wakes.load(Relaxed));
                        assert!(t.queue.effects.lock().unwrap().is_empty());
                    } else if w.delay.is_zero() {
                        assert!(
                            matches!(&after.phase,SyncPhase::WaitingForBrowser(p) if p.expires_at_unix==now+30 && p.user_code=="ABCD")
                        );
                        assert!(
                            matches!(t.queue.effects.lock().unwrap().as_slice(),[Effect::OpenUrl(u)] if u==VERIFY)
                        );
                        live = Some(scheduled(&t, serial, Duration::from_secs(2)));
                    } else {
                        let SyncPhase::WaitingForBrowser(p) = &before.phase else {
                            panic!()
                        };
                        live = None;
                        let delay =
                            w.delay + Duration::from_secs(if response == SlowDown { 5 } else { 0 });
                        let remaining = p.expires_at_unix - now;
                        let error = if remaining <= 0 {
                            assert_eq!(calls, t.fake.calls.load(Relaxed));
                            Some(Error::ExpiredToken)
                        } else {
                            match response {
                                Pending | SlowDown if delay.as_secs() as i64 > remaining => {
                                    Some(Error::ExpiredToken)
                                }
                                Pending | SlowDown => {
                                    assert_eq!(before, after);
                                    live = Some(scheduled(&t, serial, delay));
                                    None
                                }
                                Denied => Some(Error::AccessDenied),
                                Expired => Some(Error::ExpiredToken),
                                Limited => {
                                    assert_eq!(t.fake.accounts.load(Relaxed) - accounts, 3);
                                    Some(Error::RateLimited)
                                }
                                Unauthorized => Some(Error::Unauthorized),
                                Repeat | Endless => {
                                    Some(Error::Decode("Incomplete AWS response".into()))
                                }
                                Ready => {
                                    completed(&t);
                                    assert!(t.registry.catalog_version() > version);
                                    disk = after.catalog.clone();
                                    expected = disk.clone();
                                    None
                                }
                            }
                        };
                        if let Some(err) = error {
                            assert_eq!(after.phase, SyncPhase::Failed(err));
                            assert_eq!(version, t.registry.catalog_version());
                            assert!(t.queue.effects.lock().unwrap().is_empty());
                        }
                        if live.is_none() {
                            assert_eq!(serial, t.queue.serial.load(Relaxed));
                        }
                    }
                }
            }
        }
        assert_eq!(t.aws.0.snapshot().catalog, expected);
        assert_eq!(verify_disk(&t), disk);
        let root = t.root();
        let envs = expected
            .as_ref()
            .map_or(&[][..], |c| c.environments.as_slice());
        assert_eq!(root.len(), envs.len());
        for e in envs {
            assert!(root.iter().any(|i| i.key.as_str() == e.key()));
        }
    }
}

#[tear_pbt::test]
fn initial_poll_deadline() {
    property(
        gens::tuple((
            gens::constant_from([0, 1, 30, 900]),
            gens::constant_from([0, 2, 60, 1000]),
        )),
        |_, (ttl, interval)| {
            let t = Trial::new(settings());
            *t.fake.timing.lock().unwrap() = Some((ttl, interval));
            t.aws.0.start_sync(t.host.clone());
            t.queue.latest();
            if ttl == 0 {
                assert!(t.queue.jobs.lock().unwrap().is_empty());
                assert!(t.queue.effects.lock().unwrap().is_empty());
            } else {
                let timer = take(&t, "timer", false).unwrap();
                let delay = timer.delay.as_secs();
                assert_eq!(delay, interval.clamp(1, ttl.min(600)));
                t.now.fetch_add(ttl as i64, Relaxed);
                (timer.run)();
            }
            assert_eq!(
                t.aws.0.snapshot().phase,
                SyncPhase::Failed(Error::ExpiredToken)
            );
            assert_eq!(t.fake.calls.load(Relaxed), 2);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn refresh_pages() {
    use Reply::*;
    property(
        gens::tuple((
            gens::bool(),
            gens::constant_from([Repeat, Endless, Limited, Ready]),
            gens::constant_from([1, 2]),
        )),
        |_, (roles, reply, retries)| {
            let t = Trial::new(settings());
            t.sync(Ready);
            let before = verify_disk(&t);
            let version = t.registry.catalog_version();
            t.now.fetch_add(1, Relaxed);
            t.fake.accounts.store(0, Relaxed);
            t.fake.roles.store(0, Relaxed);
            if roles {
                *t.fake.role_reply.lock().unwrap() = Some(reply);
            }
            if reply == Ready {
                t.fake.throttles.store(retries, Relaxed);
            }
            t.queue.effects.lock().unwrap().clear();
            t.sync(if roles { Ready } else { reply });
            let accounts = t.fake.accounts.load(Relaxed);
            let role_calls = t.fake.roles.load(Relaxed);
            if reply == Ready {
                assert_eq!(
                    (accounts, role_calls),
                    (2 * (1 + retries), 4 * (1 + retries))
                );
                assert_eq!(t.aws.0.snapshot().phase, SyncPhase::Idle);
                assert_eq!(verify_disk(&t).unwrap().synced_at_unix, t.now.load(Relaxed));
            } else {
                let calls = if roles {
                    assert_eq!(accounts, 2);
                    role_calls
                } else {
                    assert_eq!(role_calls, 0);
                    accounts
                };
                let err = if reply == Limited {
                    assert_eq!(calls, 3);
                    Error::RateLimited
                } else {
                    assert_eq!(
                        calls,
                        if reply == Repeat {
                            2
                        } else if roles {
                            20
                        } else {
                            50
                        }
                    );
                    Error::Decode("Incomplete AWS response".into())
                };
                assert_eq!(t.aws.0.snapshot().phase, SyncPhase::Failed(err));
                assert_eq!(t.aws.0.snapshot().catalog, before);
                assert_eq!(verify_disk(&t), before);
                assert_eq!(version, t.registry.catalog_version());
                assert!(matches!(
                    t.queue.effects.lock().unwrap().as_slice(),
                    [Effect::OpenUrl(_)]
                ));
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn deferred_start_and_cache_write() {
    use Reply::*;
    property(gens::constant_from([Ready, Denied, Expired]), |_, reply| {
        let t = Trial::new(settings());
        let path = t.host.cache_dir().join("catalog.json");
        let seed = Trial::new(settings());
        seed.sync(Ready);
        let old = verify_disk(&seed).unwrap();
        let bytes = serde_json::to_vec(&old).unwrap();
        fs::write(&path, &bytes).unwrap();
        t.aws.start(t.host.clone());
        let startup = take(&t, "immediate", false).unwrap();
        t.now.fetch_add(1, Relaxed);
        t.sync(reply);
        let before = t.aws.0.snapshot();
        let version = t.registry.catalog_version();
        // Give the delayed reader stale bytes even if the sync replaced the file.
        fs::write(&path, bytes).unwrap();
        t.queue.effects.lock().unwrap().clear();
        (startup.run)();
        let after = t.aws.0.snapshot();
        assert_eq!(after.phase, before.phase);
        if reply == Ready {
            assert_eq!(before.phase, SyncPhase::Idle);
            assert_eq!(
                before.catalog.as_ref().unwrap().synced_at_unix,
                t.now.load(Relaxed)
            );
            assert_eq!(after.catalog, before.catalog);
            assert_eq!(t.registry.catalog_version(), version);
        } else {
            assert!(matches!(before.phase, SyncPhase::Failed(_)));
            assert!(before.catalog.is_none());
            assert_eq!(after.catalog, Some(old));
            assert!(t.registry.catalog_version() > version);
        }
        assert_eq!(t.root().len(), 4);
        assert!(t.queue.effects.lock().unwrap().is_empty());

        let version = t.registry.catalog_version();
        t.now.fetch_add(1, Relaxed);
        *t.fake.reply.lock().unwrap() = Ready;
        t.aws.0.start_sync(t.host.clone());
        t.queue.latest();
        t.queue.effects.lock().unwrap().clear();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        t.queue.latest();
        let failed = t.aws.0.snapshot();
        assert_eq!(failed.phase, SyncPhase::Failed(Error::CacheWrite));
        assert_eq!(failed.catalog, after.catalog);
        assert_eq!(t.registry.catalog_version(), version);
        assert!(t.queue.effects.lock().unwrap().is_empty());
        assert_eq!(t.root().len(), 4);
        fs::remove_dir(&path).unwrap();
        t.sync(Ready);
        assert_eq!(t.aws.0.snapshot().phase, SyncPhase::Idle);
        assert_eq!(verify_disk(&t).unwrap().synced_at_unix, t.now.load(Relaxed));
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
