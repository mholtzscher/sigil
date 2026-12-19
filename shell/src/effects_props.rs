use super::*;
use rune::{ClipboardContent, Env, Key, Runtime, clipboard::ClipboardOffer};
use sigil_core::{Clip, Effect, Event, Host, Manifest, Outcome, PluginId, Topic};
use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};
use tear_pbt::prelude::*;

const ID: PluginId = PluginId("watch");
#[derive(Default)]
struct Watch(Mutex<Vec<Clip>>);
impl Plugin for Watch {
    fn manifest(&self) -> Manifest {
        Manifest::new(ID.0, "Watch").subscribe(Topic::Clipboard)
    }
    fn on_event(&self, ev: &Event, _: &Host) {
        if let Event::ClipboardChanged(c) = ev {
            self.0.lock().unwrap().push(c.clone());
        }
    }
}
fn runtime(watch: Arc<Watch>) -> Runtime<Shell> {
    let mut rt = App::new(spec())
        .with_state(Shell::new(None, vec![watch], vec![]))
        .headless_runtime(SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt.state.begin_action();
    rt
}
fn finish(rt: &mut Runtime<Shell>, effects: Vec<Effect>) {
    rt.update(move |s, tx| s.finish(ID, Outcome::Done(effects), tx));
    rt.frame(0.02);
}
fn expire(rt: &mut Runtime<Shell>) {
    let end = rt.clock() + 1.4;
    for _ in 0..100 {
        rt.frame(0.1);
        if rt.clock() >= end {
            return;
        }
    }
    panic!("frame clock stalled");
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Close,
    Pop,
    Open,
    Url,
    Reveal,
    Copy,
    Paste,
    Empty,
    First,
    Last,
    MissingCommand,
}
#[tear_pbt::test]
fn dismissal() {
    use Op::*;
    let op = gens::constant_from([
        Close,
        Pop,
        Open,
        Url,
        Reveal,
        Copy,
        Copy,
        Paste,
        Empty,
        First,
        Last,
        MissingCommand,
    ]);
    property(
        (gens::vec(op, 0..=7), gens::vec(gens::bool(), 0..=3)),
        |cx, (ops, replacements)| {
            // Rune supersedes earlier writes in the same frame; see superseded_copy.
            assume!(ops.iter().filter(|op| matches!(op, Copy | Paste)).count() <= 1);
            let mut rt = runtime(Default::default());
            let generation = rt.state.generation;
            let now = ops.iter().any(|x| matches!(x, Close | Open | Url | Reveal));
            // In the fixture Paste uses the same copy fallback as Linux.
            let writes = ops.contains(&Copy) || ops.contains(&Paste);
            cx.collect(if now {
                "immediate"
            } else if writes {
                "after"
            } else {
                "stay"
            });
            if ops.is_empty() {
                cx.collect("empty");
            }
            let effects = ops
                .iter()
                .map(|x| match x {
                    Close => Effect::Close,
                    Pop => Effect::Pop,
                    Open => Effect::Open("/fixture/file".into()),
                    Url => Effect::OpenUrl("https://example.invalid".into()),
                    Reveal => Effect::Reveal("/fixture/file".into()),
                    Copy => Effect::Copy(Clip::text("copy")),
                    Paste => Effect::Paste(Clip::text("paste")),
                    Empty => Effect::Copy(Clip::default()),
                    MissingCommand => Effect::OpenCommand(sigil_core::CommandRef {
                        plugin: ID,
                        command: sigil_core::CommandId("missing"),
                    }),
                    First => Effect::Hud("one".into()),
                    Last => Effect::Hud("two".into()),
                })
                .collect();
            finish(&mut rt, effects);
            assert_eq!(rt.state.visible, !now, "immediate");
            assert_eq!(rt.state.generation, generation, "own hide");
            let mut count = 0;
            while let Some(write) = rt.take_copy_request() {
                count += 1;
                assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
                rt.frame(0.02);
            }
            assert_eq!(count > 0, writes, "clipboard dispatch");
            if now {
                assert!(rt.state.hud.is_none());
                return;
            }
            let explicit = ops.iter().rev().find_map(|x| match x {
                MissingCommand => Some("Command unavailable"),
                First => Some("one"),
                Last => Some("two"),
                Empty => Some("Nothing to copy"),
                _ => None,
            });
            assert_eq!(
                rt.state.hud.as_ref().map(|h| h.message.as_str()),
                explicit.or(writes.then_some("Copied")),
                "last feedback"
            );
            for sensitive in replacements {
                cx.collect("replacement");
                let e = if sensitive {
                    Effect::SensitiveHud {
                        text: "new".into(),
                        masked: "masked".into(),
                    }
                } else {
                    Effect::Hud("new".into())
                };
                rt.state.registry.host(ID).emit(vec![e]);
                rt.frame(0.02);
                let h = rt.state.hud.as_ref().unwrap();
                assert_eq!(h.message, "new");
                assert_eq!(
                    h.hide == effects::Hide::AfterHud,
                    writes,
                    "pending dismissal"
                );
            }
            expire(&mut rt);
            assert_eq!(rt.state.visible, !writes, "expiry");
            assert!(rt.state.hud.is_none());
            assert_eq!(rt.state.generation, generation, "timed dismissal");
        },
    )
    .example((vec![Copy, Last], vec![true, false]))
    .example((vec![Close], vec![]))
    .example((vec![], vec![]))
    .runs(20)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}

#[derive(Clone, Copy, Debug)]
enum Step {
    OwnClose,
    Escape,
    Blur,
    Toggle,
    Next,
}
#[tear_pbt::test]
fn delayed_generation() {
    use Step::*;
    let step = gens::constant_from([OwnClose, Escape, Blur, Toggle, Next]);
    property(
        (gens::vec(step, 0..=6), gens::bool(), gens::bool()),
        |cx, (steps, sensitive, early)| {
            let mut rt = runtime(Default::default());
            let (overlay, handle) = rune::OverlayHandle::pending();
            let request = || overlay.core.requests.lock().unwrap().visibility.take();
            handle.show();
            let show = request().unwrap();
            handle.hide();
            let hide = request().unwrap();
            rt.state.toast = Some(handle);
            let host = rt.state.registry.host(ID);
            let (send, jobs) = mpsc::channel();
            rt.state.workers.deferred.set(send).unwrap();
            let h = host.clone();
            host.spawn_after(Duration::from_millis(300), move || {
                let reply = h.clone();
                h.read_clipboard_text(move |_| {
                    reply.emit(vec![
                        Effect::Paste(Clip::text("worker")),
                        if sensitive {
                            Effect::SensitiveHud {
                                text: "private".into(),
                                masked: "safe".into(),
                            }
                        } else {
                            Effect::Hud("plain".into())
                        },
                    ])
                });
            });
            let job = jobs.try_recv().unwrap();
            assert!(jobs.try_recv().is_err(), "nested work deferred");
            let mut run = Some(job);
            if early {
                run.take().unwrap()();
            }
            let mut valid = true;
            for step in steps {
                let before = rt.state.generation;
                match step {
                    OwnClose => {
                        finish(&mut rt, vec![Effect::Close]);
                        assert_eq!(rt.state.generation, before);
                        cx.collect("own close");
                        continue;
                    }
                    Escape if rt.state.visible => {
                        rt.key(Key::Escape.into());
                        cx.collect("escape");
                    }
                    Blur if rt.state.visible => {
                        rt.update(Shell::hide);
                        cx.collect("blur");
                    }
                    Toggle => {
                        cx.collect(if rt.state.visible { "hide" } else { "show" });
                        rt.update(Shell::toggle);
                    }
                    Next if rt.state.visible => {
                        rt.state.begin_action();
                        cx.collect("next");
                    }
                    _ => continue,
                }
                rt.frame(0.02);
                assert_eq!(rt.state.generation, before + 1, "user transition");
                valid = false;
            }
            assert!(rt.state.workers.queue.lock().unwrap().is_empty());
            if let Some(job) = run {
                job();
            }
            for job in jobs.try_iter() {
                job();
            }
            cx.collect(if valid { "current" } else { "stale" });
            rt.frame(0.02);
            assert_eq!(
                rt.take_copy_request().as_deref(),
                valid.then_some("worker"),
                "paste generation"
            );
            assert!(rt.state.workers.queue.lock().unwrap().is_empty());
            if rt.state.visible {
                assert_eq!(
                    rt.state.hud.as_ref().unwrap().message,
                    if sensitive { "private" } else { "plain" }
                );
            } else {
                cx.collect("toast");
                assert!(rt.state.hud.is_none());
                assert_eq!(request(), Some(show), "toast requested");
                rt.update(Shell::toggle);
                assert_eq!(request(), Some(hide), "cancel on show");
            }
        },
    )
    .example((vec![OwnClose], true, false))
    .example((vec![OwnClose, Toggle], true, true))
    .runs(20)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}

#[tear_pbt::test]
fn capture_and_read() {
    const OWN: &str = "application/x-sigil-clipboard-write";
    let marker = gens::constant_from([
        ("org.nspasteboard.ConcealedType", true),
        ("org.nspasteboard.TransientType", true),
        ("org.nspasteboard.AutoGeneratedType", true),
        ("x-kde-passwordManagerHint", true),
        ("org.nspasteboard.ConcealedType.extra", false),
        ("public.png", false),
    ]);
    property(
        (
            marker,
            gens::bool(),
            gens::bool(),
            gens::constant_from(["東京", " ", "", "bad"]),
        ),
        |cx, ((name, private), upper, failed, text)| {
            let watch = Arc::new(Watch::default());
            let mut rt = runtime(watch.clone());
            let name = if upper {
                name.to_ascii_uppercase()
            } else {
                name.to_string()
            };
            cx.collect(if private { "concealed" } else { "public" });
            cx.collect(if failed { "failed write" } else { "success" });
            rt.update(Shell::clipboard_changed);
            let stale = rt.take_clipboard_read_requests().pop().unwrap();
            finish(&mut rt, vec![Effect::Copy(Clip::text("own"))]);
            let write = rt.take_copy_request().unwrap();
            assert_eq!(write.content().custom_type(OWN), Some(b"1".as_slice()));
            rt.update(Shell::clipboard_changed);
            assert!(
                rt.take_clipboard_read_requests().is_empty(),
                "pending write"
            );
            assert!(rt.complete_clipboard_read(stale.id, ClipboardContent::new("old")));
            rt.frame(0.02);
            assert!(watch.0.lock().unwrap().is_empty(), "in-flight read");
            let result = if failed {
                Err(rune::CopyError::Failed("denied".into()))
            } else {
                Ok(())
            };
            assert!(rt.complete_copy(write.id().unwrap(), result));
            rt.frame(0.02);
            assert_eq!(
                rt.state.hud.as_ref().unwrap().hide == effects::Hide::AfterHud,
                !failed
            );
            for ty in [OWN, &name] {
                rt.update(Shell::clipboard_changed);
                let read = rt.take_clipboard_read_requests().pop().unwrap();
                let content = ClipboardContent::new("new")
                    .with_html("<b>new</b>")
                    .with_offered_types(vec!["public.text".into(), ty.into()]);
                assert!(rt.complete_clipboard_read(read.id, content));
                rt.frame(0.02);
                if ty == OWN {
                    assert!(watch.0.lock().unwrap().is_empty(), "own marker");
                }
            }
            let clips = watch.0.lock().unwrap();
            assert_eq!(clips.len(), 1);
            assert_eq!(clips[0].concealed, private);
            assert_eq!(clips[0].text.as_deref(), Some("new"));
            assert_eq!(clips[0].html.as_deref(), Some("<b>new</b>"));
            assert!(clips[0].custom.is_empty());
            let board = rt.state.workers.fixture_clipboard.as_ref().unwrap();
            let bytes = if text == "bad" {
                vec![255]
            } else {
                text.as_bytes().to_vec()
            };
            use std::sync::atomic::{AtomicUsize, Ordering};
            let reads = Arc::new(AtomicUsize::new(0));
            let count = reads.clone();
            board.set_offer(
                ClipboardOffer::new()
                    .mime(name, b"secret".to_vec())
                    .mime_lazy("text/plain;charset=utf-8", move || {
                        count.fetch_add(1, Ordering::Relaxed);
                        Some(bytes.clone())
                    }),
            );
            let before = reads.load(Ordering::Relaxed);
            let (send, recv) = mpsc::channel();
            rt.state
                .registry
                .host(ID)
                .read_clipboard_text(move |v| send.send(v).unwrap());
            assert_eq!(
                recv.try_recv().unwrap().as_deref(),
                (!private && !text.is_empty() && text != "bad").then_some(text),
                "clipboard privacy"
            );
            if private {
                assert_eq!(
                    reads.load(Ordering::Relaxed),
                    before,
                    "concealed read materialized"
                );
            }
        },
    )
    .runs(20)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}

#[tear_pbt::test]
fn superseded_copy() {
    property(
        (gens::vec(gens::bool(), 2..=5), gens::bool()),
        |cx, (writes, failed)| {
            let mut rt = runtime(Default::default());
            cx.collect(if writes.len() == 2 { "pair" } else { "many" });
            finish(
                &mut rt,
                writes
                    .into_iter()
                    .map(|paste| {
                        if paste {
                            Effect::Paste(Clip::text("paste"))
                        } else {
                            Effect::Copy(Clip::text("copy"))
                        }
                    })
                    .collect(),
            );
            let write = rt.take_copy_request().unwrap();
            assert!(rt.state.hud.is_none(), "superseded writes must be silent");
            let result = if failed {
                // A later action invalidates success feedback, not a real write error.
                rt.state.begin_action();
                Err(rune::CopyError::Failed("denied".into()))
            } else {
                Ok(())
            };
            assert!(rt.complete_copy(write.id().unwrap(), result));
            rt.frame(0.02);
            let hud = rt.state.hud.as_ref().expect("missing final write feedback");
            assert_eq!(
                hud.message,
                if failed {
                    "Clipboard write failed"
                } else {
                    "Copied"
                }
            );
            assert_eq!(hud.hide == effects::Hide::AfterHud, !failed);
        },
    )
    .example((vec![false, false], true))
    .example((vec![false, false], false))
    .runs(20)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}

#[tear_pbt::test]
fn empty_done_is_inert() {
    property(gens::vec(gens::bool(), 0..=3), |cx, replacements| {
        let mut rt = runtime(Default::default());
        finish(&mut rt, vec![Effect::Copy(Clip::text("one"))]);
        let write = rt.take_copy_request().unwrap();
        assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
        rt.frame(0.02);
        for flag in replacements {
            cx.collect("replaced");
            finish(&mut rt, vec![Effect::Hud(flag.to_string())]);
        }
        finish(&mut rt, vec![]);
        expire(&mut rt);
        assert!(!rt.state.visible, "empty batch cancelled pending hide");
    })
    .runs(20)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}

#[tear_pbt::test]
fn pop_only_returns_from_the_originating_frame() {
    property(gens::vec(gens::bool(), 1..=8), |_, steps| {
        let mut rt = runtime(Default::default());
        let mut depth = 0usize;
        for push in steps {
            if push {
                rt.update(|s, tx| s.push(ID, Box::<crate::tests::PopView>::default(), tx));
                depth += 1;
            } else {
                rt.state.begin_action();
                finish(&mut rt, vec![Effect::Pop, Effect::Pop]);
                depth = depth.saturating_sub(1);
            }
            assert_eq!(rt.state.stack.len(), depth);
            assert!(rt.state.visible);
        }
    })
    .example(vec![true, true, false, false, false])
    .runs(16)
    .check();
}
