use super::{MessageView, Ops};
use crate::crypto::{DecryptError, MAX_ARMOR_BYTES, MAX_PLAINTEXT_BYTES, Recipient};
use sigil_core::{
    Accessory, Effect, FieldKind, Host, ItemKey, Manifest, Outcome, Payload, Plugin, PluginId,
    Registry, Run, Screen, Services, View,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tear_pbt::prelude::*;

const ARMOR: &str = "-----BEGIN AGE ENCRYPTED FILE-----\nZm9v\n-----END AGE ENCRYPTED FILE-----";
const ARMOR_CRLF: &str =
    "-----BEGIN AGE ENCRYPTED FILE-----\r\nZm9v\r\n-----END AGE ENCRYPTED FILE-----";
const PASS_ARMOR: &str =
    "-----BEGIN AGE ENCRYPTED FILE-----\nneeds-pass\n-----END AGE ENCRYPTED FILE-----";
const SECRET: &str = "top secret message";
const WRONG_PASS: &str = "wrong-pass-secret";

type Job = Box<dyn FnOnce() + Send>;
type Reply = Box<dyn FnOnce(Option<String>) + Send>;

#[derive(Default)]
struct Fake {
    jobs: Mutex<Vec<Job>>,
    replies: Mutex<Vec<Reply>>,
    effects: Mutex<Vec<Effect>>,
}

impl Fake {
    fn drain(&self) {
        loop {
            let job = {
                let mut jobs = self.jobs.lock().unwrap();
                if jobs.is_empty() {
                    break;
                }
                jobs.remove(0)
            };
            job();
        }
    }
    fn deliver_clipboard(&self, text: Option<String>) {
        if let Some(reply) = self.replies.lock().unwrap().pop() {
            reply(text);
        }
    }
    fn effect_count(&self) -> usize {
        self.effects.lock().unwrap().len()
    }
    fn pending(&self) -> usize {
        self.jobs.lock().unwrap().len()
    }
    fn run_at(&self, index: usize) {
        let job = self.jobs.lock().unwrap().remove(index);
        job();
    }
}

impl Services for Fake {
    fn spawn(&self, job: Job) {
        self.jobs.lock().unwrap().push(job);
    }
    fn wake(&self) {}
    fn emit(&self, _: PluginId, effects: Vec<Effect>) {
        self.effects.lock().unwrap().extend(effects);
    }
    fn read_clipboard_text(&self, reply: Reply) {
        self.replies.lock().unwrap().push(reply);
    }
    fn data_dir(&self) -> std::path::PathBuf {
        panic!("unexpected storage access")
    }
    fn cache_dir(&self) -> std::path::PathBuf {
        panic!("unexpected storage access")
    }
}

// Stateless fakes keyed by input; no globals, no filesystem, no real crypto.
fn fake_lookup(login: &str) -> Result<Recipient, &'static str> {
    if login == "failuser" {
        Err("No supported keys found for this user")
    } else {
        Ok(Recipient {
            login: login.to_string(),
            fingerprints: vec![
                "SHA256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
                "SHA256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            ],
            keys: Vec::new(),
        })
    }
}

fn fake_encrypt(recipient: &Recipient, _plaintext: &str) -> Result<String, &'static str> {
    if recipient.login == "encfail" {
        Err("Encryption failed")
    } else {
        Ok(ARMOR.to_string())
    }
}

fn fake_decrypt(armor: &str, path: &str, pass: Option<&str>) -> Result<String, DecryptError> {
    if path == "bad-path" {
        return Err(DecryptError::Failed("bad path"));
    }
    if armor.contains("needs-pass") {
        return match pass {
            Some("correct") => Ok(SECRET.to_string()),
            Some(_) => Err(DecryptError::Failed("Wrong passphrase for this key")),
            None => Err(DecryptError::PassphraseRequired),
        };
    }
    if armor.contains("Zm9v") {
        // Reports whether CRLF reached the worker intact.
        Ok(if armor.contains("\r\n") {
            "exact bytes"
        } else {
            "normalized bytes"
        }
        .to_string())
    } else {
        Err(DecryptError::Failed("Not age armor"))
    }
}

const OPS: Ops = Ops {
    lookup: fake_lookup,
    encrypt: fake_encrypt,
    decrypt: fake_decrypt,
};

/// Minimal registered plugin so hosts come from a real Registry instance
/// (replace() retires them and calls stop(), unlike an unregistered host).
struct Harness {
    stops: Arc<AtomicUsize>,
}

impl Plugin for Harness {
    fn manifest(&self) -> Manifest {
        Manifest::new("message", "Message")
    }
    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
}

fn host(service: &Arc<Fake>) -> Host {
    Registry::new(vec![], service.clone())
        .unwrap()
        .host(PluginId("message"))
}

fn pump(view: &mut dyn View, service: &Fake) -> Option<String> {
    let mut taken = None;
    for _ in 0..16 {
        service.drain();
        let changed = view.poll();
        if let Some(query) = view.take_query() {
            view.set_query(&query);
            taken = Some(query);
            continue;
        }
        if !changed {
            break;
        }
    }
    taken
}

fn items(view: &dyn View) -> Vec<&sigil_core::Item> {
    match view.screen() {
        Screen::List { sections } => sections.iter().flat_map(|s| &s.items).collect(),
        _ => Vec::new(),
    }
}

fn visible_strings(view: &dyn View) -> Vec<String> {
    let mut out = vec![view.title().to_string()];
    match view.screen() {
        Screen::List { sections } => {
            for item in sections.iter().flat_map(|s| &s.items) {
                out.push(item.title.clone());
                if let Some(sub) = &item.subtitle {
                    out.push(sub.clone());
                }
                for acc in &item.accessories {
                    match acc {
                        Accessory::Text(t) | Accessory::Tag(t) => out.push(t.clone()),
                    }
                }
            }
        }
        Screen::Form(form) => {
            for field in &form.fields {
                out.push(field.label.clone());
                out.push(field.placeholder.clone());
                if let Some(e) = &field.error {
                    out.push(e.clone());
                }
            }
            out.push(form.submit_title.clone());
        }
        _ => {}
    }
    out
}

fn assert_no_secrets(view: &dyn View) {
    let joined = visible_strings(view).join("\u{1f}");
    for secret in [SECRET, WRONG_PASS, "Zm9v", "needs-pass"] {
        assert!(
            !joined.contains(secret),
            "secret {secret:?} leaked: {joined:?}"
        );
    }
}

fn payload_present(view: &dyn View, action: &str) -> bool {
    items(view).iter().any(|item| {
        item.actions
            .iter()
            .any(|a| matches!(&a.run, Run::Plugin(Payload(p)) if p.as_ref() == action))
    })
}

fn perform(view: &mut dyn View, action: &str, h: &Host) -> Outcome {
    view.perform(Payload(action.into()), h)
}

fn pushed(view: &mut dyn View, action: &str, h: &Host) -> Box<dyn View> {
    match perform(view, action, h) {
        Outcome::Push(child) => child,
        Outcome::Done(e) => panic!("expected push, got {e:?}"),
    }
}

fn ensure_username_form(view: &mut dyn View, h: &Host) {
    if !matches!(view.screen(), Screen::Form(_)) {
        view.perform(Payload("change-username".into()), h);
    }
}

fn fresh_encrypt_child(h: &Host, service: &Fake, login: &str) -> Box<dyn View> {
    let mut child = encrypt_form(h);
    child.set_field("username", login.to_string());
    child.submit(h);
    pump(&mut *child, service);
    child
}

#[tear_pbt::test]
fn armor_detection_requires_complete_markers() {
    let begin = "-----BEGIN AGE ENCRYPTED FILE-----";
    let end = "-----END AGE ENCRYPTED FILE-----";
    let cases = gens::constant_from([
        (format!("{begin}\nZm9v\n{end}"), true),
        (format!("{begin}\r\nZm9v\r\n{end}"), true),
        (format!("  {begin}  \n Zm9v \n  {end}  "), true),
        (format!("{begin}\nline1\nline2\n{end}"), true),
        (format!("{begin}\nZm9v"), false),
        (format!("{begin}\n{end}"), false),
        (format!("{begin}\n   \n{end}"), false),
        (format!("{end}\nZm9v\n{begin}"), false),
        (format!("junk\n{begin}\nZm9v\n{end}"), false),
        (format!("{begin}\nZm9v\n{end}\njunk"), false),
        (format!("{begin}x\nZm9v\n{end}"), false),
        (format!("{begin}\nZm9v\n{end}x"), false),
        (
            "-----BEGIN AGE ENCRYPTED FILE----\nZm9v\n-----END AGE ENCRYPTED FILE-----".to_string(),
            false,
        ),
        (
            format!("-----begin age encrypted file-----\nZm9v\n{end}"),
            false,
        ),
        (
            "plain text with -----BEGIN AGE ENCRYPTED FILE----- inside".to_string(),
            false,
        ),
        (String::new(), false),
    ]);
    property(cases, |_, (text, expected)| {
        assert_eq!(crate::is_armored(&text), expected, "{text:?}");
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn compose_clipboard_and_history_workflow() {
    property(gens::vec(gens::usize_range(0..=10usize), 1..=24usize), |_, steps| {
        let service = Arc::new(Fake::default());
        let h = host(&service);
        let mut view = super::compose(h.clone());
        for step in steps.into_iter().chain([10]) {
            match step {
                0 => view = super::compose(h.clone()),
                1 => {
                    service.deliver_clipboard(Some(
                        "-----BEGIN AGE ENCRYPTED FILE-----\nZm9v".to_string(),
                    ));
                    assert_eq!(pump(&mut *view, &service), None, "partial armor never offered");
                }
                2 => {
                    view = super::compose(h.clone());
                    service.deliver_clipboard(Some(ARMOR_CRLF.to_string()));
                    assert_eq!(pump(&mut *view, &service), Some(ARMOR_CRLF.to_string()));
                    assert!(payload_present(&*view, "decrypt"));
                }
                3 => {
                    view = super::compose(h.clone());
                    view.set_query(SECRET);
                    service.deliver_clipboard(Some(ARMOR.to_string()));
                    assert_eq!(pump(&mut *view, &service), None, "edit never clobbered");
                    assert!(payload_present(&*view, "encrypt"));
                    assert!(!payload_present(&*view, "decrypt"));
                }
                4 => {
                    // Fake ops so decrypt is keyed to the exact armor bytes.
                    let history = h.latest::<Option<String>>();
                    history.request(|| Some(ARMOR_CRLF.to_string()));
                    view = Box::new(MessageView::compose(OPS, None, Some(history)));
                    let _ = &view;
                    pump(&mut *view, &service);
                    assert_eq!(view.title(), "Decrypt Message");
                    view.set_field("key_path", "good-key".to_string());
                    view.submit(&h);
                    pump(&mut *view, &service);
                    let rows = items(&*view);
                    assert_eq!(view.detail(&rows[0].key.clone()).unwrap().markdown, "exact bytes");
                }
                5 => {
                    view = super::from_history(h.clone(), || Some("one\r\ntwo".to_string()));
                    pump(&mut *view, &service);
                    assert_eq!(view.title(), "Encrypt Message");
                    assert!(matches!(view.screen(), Screen::Form(_)));
                }
                6 => {
                    view = super::from_history(h.clone(), || None);
                    pump(&mut *view, &service);
                    assert!(items(&*view)[0].title.contains("Couldn't load"));
                }
                7 => {
                    let big = "a".repeat(MAX_PLAINTEXT_BYTES + 1);
                    view = super::from_history(h.clone(), move || Some(big));
                    pump(&mut *view, &service);
                    assert!(items(&*view)[0].subtitle.as_deref().unwrap_or("").contains("1 MiB"));
                }
                8 => {
                    view = super::from_history(h.clone(), || Some(ARMOR.to_string()));
                    view.set_query("typed");
                    pump(&mut *view, &service);
                    assert!(payload_present(&*view, "encrypt"), "history does not clobber edits");
                    assert!(!payload_present(&*view, "decrypt"));
                }
                9 => {
                    view = super::compose(h.clone());
                    let big_armor = format!(
                        "-----BEGIN AGE ENCRYPTED FILE-----\n{}\n-----END AGE ENCRYPTED FILE-----",
                        "a".repeat(MAX_ARMOR_BYTES)
                    );
                    view.set_query(&big_armor);
                    let detail = view.detail(&items(&*view)[0].key.clone()).unwrap();
                    assert_eq!(detail.markdown, "Encrypted text exceeds the 4 MiB limit");
                }
                _ => {
                    drop(view);
                    service.drain();
                    view = super::compose(h.clone());
                    assert_eq!(view.title(), "Message");
                }
            }
            assert_no_secrets(&*view);
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn encrypt_decrypt_workflow_through_perform() {
    property(gens::vec(gens::usize_range(0..=11usize), 1..=24usize), |_, steps| {
        let service = Arc::new(Fake::default());
        let h = host(&service);
        let mut child: Box<dyn View> = Box::new(MessageView::compose(OPS, None, None));
        child.set_query(SECRET);
        child = pushed(&mut *child, "encrypt", &h);
        for step in steps.into_iter().chain([11]) {
            match step {
                0 => {
                    ensure_username_form(&mut *child, &h);
                    child.set_field("username", "-bad--name".to_string());
                    child.submit(&h);
                    let Screen::Form(form) = child.screen() else { panic!("form") };
                    assert!(form.fields[0].error.is_some());
                }
                1 => {
                    ensure_username_form(&mut *child, &h);
                    child.set_field("username", SECRET.to_string());
                    child.submit(&h);
                    let Screen::Form(form) = child.screen() else { panic!("form") };
                    let err = form.fields[0].error.clone().unwrap();
                    assert!(!err.contains(SECRET), "error never echoes the message");
                    assert!(matches!(child.screen(), Screen::Form(_)));
                }
                2 => {
                    ensure_username_form(&mut *child, &h);
                    child.set_field("username", "octocat".to_string());
                    child.submit(&h);
                    assert!(items(&*child)[0].title.contains("Looking up"));
                    pump(&mut *child, &service);
                    let rows = items(&*child);
                    let confirm = rows.iter().find(|i| i.title == "Encrypt & Copy").unwrap();
                    assert!(confirm.sensitive.is_none(), "public confirm stays reviewable masked");
                    assert!(confirm.subtitle.as_deref().unwrap().contains("@octocat"));
                    let detail = child.detail(&confirm.key.clone()).unwrap();
                    assert!(detail.markdown.contains("@octocat"));
                    assert!(detail.markdown.contains("SHA256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
                    assert!(detail.metadata.iter().all(|m| !m.value.contains("SHA256:")));
                }
                3 => {
                    if items(&*child).iter().any(|i| i.title == "Encrypt & Copy") {
                        let before = service.effect_count();
                        perform(&mut *child, "confirm", &h);
                        pump(&mut *child, &service);
                        let emitted = service.effects.lock().unwrap();
                        assert_eq!(emitted.len(), before + 1, "copy emitted exactly once");
                        assert!(matches!(&emitted[before], Effect::Copy(c) if c.text.as_deref() == Some(ARMOR)));
                        drop(emitted);
                        let rows = items(&*child);
                        assert_eq!(rows[0].title, "Encrypted message");
                        assert!(rows[0].actions.iter().all(|a| matches!(a.run, Run::Effect(Effect::Close))));
                    }
                }
                4 => {
                    let mut parent: Box<dyn View> = Box::new(MessageView::compose(OPS, None, None));
                    parent.set_query(SECRET);
                    let mut stale = pushed(&mut *parent, "encrypt", &h);
                    stale.set_field("username", "octocat".to_string());
                    stale.submit(&h);
                    perform(&mut *stale, "cancel", &h);
                    pump(&mut *stale, &service);
                    assert!(matches!(stale.screen(), Screen::Form(_)), "cancel returns to username form");
                }
                5 => {
                    let mut failing = fresh_encrypt_child(&h, &service, "failuser");
                    assert_eq!(items(&*failing)[0].title, "Key lookup failed");
                    perform(&mut *failing, "retry-lookup", &h);
                    pump(&mut *failing, &service);
                    assert_eq!(items(&*failing)[0].title, "Key lookup failed");
                    perform(&mut *failing, "change-username", &h);
                    assert!(matches!(failing.screen(), Screen::Form(_)));
                }
                6 => {
                    let mut failing = fresh_encrypt_child(&h, &service, "encfail");
                    perform(&mut *failing, "confirm", &h);
                    pump(&mut *failing, &service);
                    assert_eq!(items(&*failing)[0].title, "Encryption failed");
                    perform(&mut *failing, "confirm", &h);
                    pump(&mut *failing, &service);
                    assert_eq!(items(&*failing)[0].title, "Encryption failed");
                }
                7 => {
                    let mut parent: Box<dyn View> = Box::new(MessageView::compose(OPS, None, None));
                    parent.set_query(PASS_ARMOR);
                    let mut dec = pushed(&mut *parent, "decrypt", &h);
                    let Screen::Form(form) = dec.screen() else { panic!("path form") };
                    assert_eq!(form.fields.len(), 1);
                    assert_eq!(form.fields[0].value, "~/.ssh/id_ed25519");
                    dec.set_field("key_path", String::new());
                    dec.submit(&h);
                    let Screen::Form(form) = dec.screen() else { panic!("path form") };
                    assert!(form.fields[0].error.is_some());
                    dec.set_field("key_path", "good-key".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    let Screen::Form(form) = dec.screen() else { panic!("passphrase form") };
                    assert_eq!(form.fields[0].id, "passphrase");
                    assert!(matches!(form.fields[0].kind, FieldKind::Password));
                    assert_eq!(form.fields[1].value, "good-key");
                    dec.set_field("key_path", "other-key".to_string());
                    let Screen::Form(form) = dec.screen() else { panic!("path form") };
                    assert_eq!(form.fields.len(), 1, "path edit resets passphrase need");
                    dec.set_field("key_path", "good-key".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    dec.set_field("passphrase", WRONG_PASS.to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    assert_eq!(items(&*dec)[0].title, "Decryption failed");
                    perform(&mut *dec, "retry", &h);
                    let Screen::Form(form) = dec.screen() else { panic!("passphrase form") };
                    assert_eq!(form.fields[0].value, "", "passphrase cleared after failure");
                    dec.set_field("passphrase", "correct".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    let rows = items(&*dec);
                    assert!(rows[0].sensitive.is_some(), "plaintext result stays masked-capable");
                    assert_eq!(dec.detail(&rows[0].key.clone()).unwrap().markdown, SECRET);
                    let Outcome::Done(effects) = perform(&mut *dec, "copy", &h) else {
                        panic!("copy is an effect")
                    };
                    assert!(effects.iter().any(|e| matches!(e, Effect::Copy(c) if c.text.as_deref() == Some(SECRET))));
                }
                8 => {
                    let before = service.effect_count();
                    let mut parent: Box<dyn View> = Box::new(MessageView::compose(OPS, None, None));
                    parent.set_query(PASS_ARMOR);
                    let mut dec = pushed(&mut *parent, "decrypt", &h);
                    dec.set_field("key_path", "good-key".to_string());
                    dec.submit(&h);
                    drop(dec);
                    drop(parent);
                    service.drain();
                    assert_eq!(service.effect_count(), before, "dismissal emits nothing");
                }
                _ => {
                    // 9..=11: a fresh compose still works after the flows above.
                    let mut parent: Box<dyn View> = Box::new(MessageView::compose(OPS, None, None));
                    parent.set_query(SECRET);
                    assert!(payload_present(&*parent, "encrypt"));
                }
            }
            assert_no_secrets(&*child);
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn encrypt_form(h: &Host) -> Box<dyn View> {
    let mut parent: Box<dyn View> = Box::new(MessageView::compose(OPS, None, None));
    parent.set_query(SECRET);
    pushed(&mut *parent, "encrypt", h)
}

#[tear_pbt::test]
fn job_reordering_rounds_never_deliver_stale_work() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        Finish,
        CancelEncrypt,
        DropView,
        ReplaceEncrypt,
        CancelLookup,
        ReplaceLookup,
    }
    use Step::*;

    property(
        gens::vec(
            gens::tuple((
                gens::constant_from(["bob", "carol", "failuser"]),
                gens::bool(),
                gens::constant_from([Finish, CancelEncrypt, DropView, ReplaceEncrypt, CancelLookup, ReplaceLookup]),
            )),
            1..=6usize,
        ),
        |_, rounds| {
            let service = Arc::new(Fake::default());
            let stops = Arc::new(AtomicUsize::new(0));
            let registry = Registry::new(
                vec![Arc::new(Harness {
                    stops: stops.clone(),
                })],
                service.clone(),
            )
            .unwrap();
            registry.start();
            let replace = |old: &Host| {
                let before = stops.load(Ordering::SeqCst);
                registry.replace(Arc::new(Harness { stops: stops.clone() })).unwrap();
                assert!(!old.is_active(), "replaced host retired");
                assert_eq!(stops.load(Ordering::SeqCst), before + 1, "stop on replace");
            };
            for (login_b, newest_first, intervention) in rounds {
                let h = registry.host(PluginId("message"));
                assert_eq!(service.pending(), 0, "queue empty at round boundary");
                let effects_start = service.effect_count();
                let mut child = encrypt_form(&h);
                child.set_field("username", "alice".to_string());
                child.submit(&h);
                perform(&mut *child, "cancel", &h);
                child.set_field("username", login_b.to_string());
                child.submit(&h);
                assert_eq!(service.pending(), 2, "alice and live lookups queued");
                assert_eq!(service.effect_count(), effects_start, "submits emit nothing");
                if intervention == CancelLookup {
                    perform(&mut *child, "cancel", &h);
                } else if intervention == ReplaceLookup {
                    replace(&h);
                }
                let assert_outcome = |view: &dyn View| {
                    if login_b == "failuser" {
                        assert_eq!(items(view)[0].title, "Key lookup failed");
                    } else {
                        let subtitle = items(view)[0].subtitle.clone().unwrap_or_default();
                        assert!(subtitle.contains(&format!("@{login_b}")), "keys for @{login_b}: {subtitle}");
                    }
                };
                // The queue starts with the cancelled lookup for alice.
                for (index, live_ran) in [(usize::from(newest_first), newest_first), (0, true)] {
                    service.run_at(index);
                    child.poll();
                    assert_eq!(service.effect_count(), effects_start, "lookup completion emits nothing");
                    if intervention == CancelLookup {
                        assert!(matches!(child.screen(), Screen::Form(_)), "cancelled lookup stays form");
                    } else if intervention != ReplaceLookup {
                        if live_ran {
                            assert_outcome(&*child);
                        } else {
                            assert!(items(&*child)[0].title.contains("Looking up"), "stale first job changes nothing");
                        }
                    }
                }
                assert_eq!(service.pending(), 0, "both lookup jobs consumed");
                if login_b == "failuser" || matches!(intervention, CancelLookup | ReplaceLookup) {
                    continue;
                }
                perform(&mut *child, "confirm", &h);
                assert_eq!(service.pending(), 1, "one encrypt job queued");
                assert_eq!(service.effect_count(), effects_start, "confirm alone emits nothing");
                if intervention == DropView {
                    drop(child);
                    service.run_at(0);
                    assert_eq!(service.effect_count(), effects_start, "dropped encrypt emits nothing");
                    continue;
                }
                if intervention == CancelEncrypt {
                    perform(&mut *child, "cancel", &h);
                } else if intervention == ReplaceEncrypt {
                    replace(&h);
                }
                service.run_at(0);
                child.poll();
                child.poll();
                if intervention == Finish {
                    assert_eq!(service.effect_count(), effects_start + 1, "one live armor copy");
                    let emitted = service.effects.lock().unwrap();
                    assert!(matches!(emitted.last(), Some(Effect::Copy(c)) if c.text.as_deref() == Some(ARMOR)));
                    assert_eq!(items(&*child)[0].title, "Encrypted message");
                } else {
                    assert_eq!(service.effect_count(), effects_start, "stale encrypt emits nothing");
                    if intervention == CancelEncrypt {
                        assert!(matches!(child.screen(), Screen::Form(_)));
                    }
                }
                assert_no_secrets(&*child);
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn decrypt_resubmit_reversed_old_job_is_stale() {
    let service = Arc::new(Fake::default());
    let h = host(&service);
    let mut parent: Box<dyn View> = Box::new(MessageView::compose(OPS, None, None));
    parent.set_query(PASS_ARMOR);
    let mut dec = pushed(&mut *parent, "decrypt", &h);
    dec.set_field("key_path", "good-key".to_string());
    dec.submit(&h);
    service.run_at(0);
    dec.poll();
    dec.set_field("passphrase", "correct".to_string());
    dec.submit(&h);
    perform(&mut *dec, "cancel", &h);
    dec.set_field("key_path", "good-key".to_string());
    dec.submit(&h);
    assert_eq!(service.pending(), 2);
    service.run_at(1);
    dec.poll();
    let Screen::Form(form) = dec.screen() else {
        panic!("passphrase form")
    };
    assert_eq!(form.fields[0].id, "passphrase");
    service.run_at(0);
    dec.poll();
    assert!(
        matches!(dec.screen(), Screen::Form(_)),
        "stale decrypt delivers nothing"
    );
    assert_eq!(service.pending(), 0);
    assert_eq!(service.effect_count(), 0);
}

#[test]
fn fixtures_match_their_scenes() {
    for scene in [
        "message-compose",
        "message-keys",
        "message-identity",
        "message-path",
        "message-passphrase",
        "message-result",
        "message-masked",
    ] {
        assert!(!super::fixture(scene).title().is_empty(), "{scene}");
    }
    let path = super::fixture("message-path");
    let Screen::Form(form) = path.screen() else {
        panic!("path form")
    };
    assert_eq!(form.fields[0].value, "~/.ssh/id_ed25519");
    let pass = super::fixture("message-passphrase");
    let Screen::Form(form) = pass.screen() else {
        panic!("passphrase form")
    };
    assert_eq!(form.fields[0].id, "passphrase");
    let masked = super::fixture("message-masked");
    let row = &items(&*masked)[0];
    assert_eq!(row.sensitive.as_deref(), Some("Decrypted message"));
    assert_eq!(
        masked.detail(&row.key.clone()).unwrap().markdown,
        "Fixture plaintext"
    );
    let keys = super::fixture("message-keys");
    let detail = keys.detail(&ItemKey::from("confirm")).unwrap();
    assert!(detail.markdown.contains("@fixture-user"));
    assert!(
        detail
            .markdown
            .contains("SHA256:fixture00000000000000000000000000000000000")
    );
}
