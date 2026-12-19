use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use rune::{App, Env, Key};
use sigil_core::Run;
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
};

#[test]
fn eligibility_requires_all_four_conditions() {
    for (debug, disabled, fixture, supported, expected) in [
        (false, false, false, true, true),
        (true, false, false, true, false),
        (false, true, false, true, false),
        (false, false, true, true, false),
        (false, false, false, false, false),
    ] {
        assert_eq!(eligible(debug, disabled, fixture, supported), expected);
    }
}

fn action(s: &Shell, title: &str) -> Option<Run> {
    s.registry
        .search_job(sigil_core::Query::new(title), crate::fixture::scores(), 100)()
    .into_iter()
    .find(|hit| hit.data.title == title)
    .map(|hit| hit.data.actions.primary().run.clone())
}

#[test]
fn manual_check_keeps_fixture_update_pinned() {
    let mut rt = App::new(crate::spec()).headless_runtime(crate::SIZE, Env::new(true, 1.));
    crate::fixture::update_ready(&mut rt.state);
    rt.state.publish_sigil();
    rt.key(Key::Text("check for updates".into()).into());
    rt.frame(0.02);
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    rt.frame(0.02);

    assert_eq!(
        rt.state.hud.as_ref().unwrap().message,
        "Sigil v0.3.0 is ready — restart to update"
    );
    assert!(matches!(rt.state.updates.phase, Phase::Idle));
    assert!(matches!(rt.state.updates.offer, Some(Offer::Staged { .. })));
    rt.state.input.text.clear();
    rt.state.request();
    rt.frame(0.02);
    assert_eq!(
        rt.state.root_hits[0].data.title,
        "Restart to Update Sigil (v0.3.0)"
    );
}

#[test]
fn manual_dev_check_with_no_published_release() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let mut rt = App::new(crate::spec()).headless_runtime(crate::SIZE, Env::new(true, 1.));
    rt.state.updates.enabled = true;
    rt.state.updates.settings.check = false;
    rt.state.updates.settings.channel = Channel::Dev;
    rt.state.updates.fetch.feed = |channel, _| {
        assert_eq!(channel, Channel::Dev);
        CALLS.fetch_add(1, Ordering::Relaxed);
        Ok(FeedResponse::Missing)
    };
    rt.state.publish_sigil();
    rt.state.start_updates();
    for _ in 0..3 {
        rt.frame(11.);
    }
    assert_eq!(CALLS.load(Ordering::Relaxed), 0);
    rt.key(Key::Text("check for updates".into()).into());
    rt.frame(0.02);
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    rt.frame(0.02);
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    assert!(matches!(rt.state.updates.phase, Phase::Idle));
    assert_eq!(
        rt.state.hud.as_ref().unwrap().message,
        format!("Sigil v{} is up to date", running_version())
    );
}

#[test]
fn unreceipted_or_moved_copy_only_links_to_release() {
    static DOWNLOADS: AtomicUsize = AtomicUsize::new(0);
    const NOTES: &str = "https://github.com/mholtzscher/sigil/releases/tag/v99.0.0";
    for moved in [false, true] {
        let s = &mut Shell::new(None, vec![Arc::new(crate::streamer::Sigil)], vec![]);
        s.registry.start();
        s.updates.enabled = true;
        let sandbox = s.workers.sandbox.as_ref().unwrap().path().to_owned();
        let data = s.workers.data_dir();
        let receipt = data.join("install.json");
        let contents = serde_json::json!({"schema":1,"method":"script","root":sandbox}).to_string();
        if moved {
            fs::create_dir(&data).unwrap();
            fs::write(&receipt, &contents).unwrap();
            assert!(receipt::read(&data).is_some());
        }
        let fetch = Fetch {
            feed: |_, _| {
                let target = serde_json::json!({"url":"https://github.com/mholtzscher/sigil/releases/download/v99.0.0/archive","size":1,"sha256":"a".repeat(64),"signature":STANDARD.encode([0;64])});
                let feed = serde_json::json!({"schema":1,"app":"sigil","channel":"stable","release":{"version":"99.0.0","published_at":"2026-12-19T00:00:00Z","notes_url":NOTES,"targets":{"linux-x64":target,"macos-arm64":target}}});
                Ok(FeedResponse::Body(feed.to_string().into_bytes(), None))
            },
            artifact: |_| {
                DOWNLOADS.fetch_add(1, Ordering::Relaxed);
                Err("Unexpected download".into())
            },
        };
        let result = fetch
            .check(
                Channel::Stable,
                &s.workers,
                |_| panic!("unexpected staging"),
                None,
                None,
            )
            .unwrap();
        s.updates.finished(Ok(result));
        s.publish_sigil();
        assert!(
            matches!(action(s,"Download Sigil v99.0.0"),Some(Run::Effect(Effect::OpenUrl(url))) if url==NOTES)
        );
        assert_eq!(DOWNLOADS.load(Ordering::Relaxed), 0);
        assert!(!s.workers.cache_dir().exists());
        assert_eq!(fs::read_dir(&sandbox).unwrap().count(), usize::from(moved));
        if moved {
            assert_eq!(fs::read_dir(data).unwrap().count(), 1);
            assert_eq!(fs::read_to_string(receipt).unwrap(), contents);
        }
    }
}

fn staged(s: &Shell, patch: u64) {
    let u = &s.updates;
    u.send
        .send(Event::Done(
            u.generation,
            Ok(Outcome::New(Offer::Staged {
                version: Version::new(1, 2, patch),
                staged: "missing".into(),
            })),
        ))
        .unwrap();
}

#[test]
fn staged_offer_survives_failed_check_and_streamer_toggle() {
    let mut rt = App::new(crate::spec()).headless_runtime(crate::SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.state.updates.enabled = true;
    rt.state.updates.settings.check = false;
    rt.state.login.enabled = Some(false);
    rt.state.updates.fetch.feed = |_, _| Err(io::Error::other("GitHub is offline.").into());
    staged(&rt.state, 3);
    rt.frame(0.02);
    assert_eq!(
        rt.state.hud.as_ref().unwrap().message,
        "Sigil v1.2.3 is ready — restart to update"
    );
    rt.key(Key::Text("check for updates".into()).into());
    rt.frame(0.02);
    rt.key(Key::Enter.into());
    rt.frame(0.02);
    rt.frame(0.02);
    assert_eq!(
        rt.state.hud.as_ref().unwrap().message,
        "Update failed: GitHub is offline."
    );
    assert!(matches!(rt.state.updates.phase, Phase::Failed));
    assert!(rt.state.toggle_streamer().is_none());
    let first = "Restart to Update Sigil (v1.2.3)";
    for (title, payload) in [
        (first, RESTART),
        ("Turn Launch at Login On", crate::login::LOGIN),
    ] {
        assert!(matches!(action(&rt.state,title),Some(Run::Plugin(p)) if p.0.as_ref()==payload));
    }
    assert!(matches!(
        action(&rt.state, "Turn Streamer Mode Off"),
        Some(Run::Effect(Effect::ToggleStreamerMode))
    ));
    staged(&rt.state, 4);
    rt.frame(0.02);
    assert!(action(&rt.state, first).is_none());
    let second = "Restart to Update Sigil (v1.2.4)";
    assert!(action(&rt.state, second).is_some());
    let (send, jobs) = mpsc::channel();
    rt.state.workers.deferred.set(send).unwrap();
    rt.state.restart_to_update();
    assert!(matches!(rt.state.updates.phase, Phase::Restarting));
    let job = jobs.try_recv().unwrap();
    std::thread::spawn(job).join().unwrap();
    rt.frame(0.02);
    assert!(matches!(rt.state.updates.phase, Phase::Idle));
    assert!(
        rt.state
            .hud
            .as_ref()
            .unwrap()
            .message
            .starts_with("Update failed: ")
    );
    assert!(action(&rt.state, second).is_none());
}

#[test]
fn silent_retries_are_bounded_and_reset() {
    let mut u = Updates::new(true);
    for seconds in [60, 120, 240, 480, 960, 1920, 3600, 3600] {
        assert_eq!(u.finished(Err("offline".into())), (seconds, None));
    }
    assert_eq!(u.finished(Ok(Outcome::Current(None))), (3600, None));
    assert_eq!(u.finished(Err("offline".into())), (60, None));
    u.settings.channel = Channel::Dev;
    assert_eq!(u.finished(Ok(Outcome::Current(None))), (600, None));
}
