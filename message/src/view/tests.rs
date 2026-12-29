use super::{MessageView, Ops};
use crate::crypto::{DecryptError, MAX_ARMOR_BYTES, MAX_PLAINTEXT_BYTES, Recipient};
use sigil_core::{
    Accessory, Effect, Field, FieldKind, Form, Host, ItemKey, Manifest, Outcome, Payload, Plugin,
    PluginId, Registry, Run, Screen, Services, View,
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
const DEFAULT_KEY: &str = "~/.ssh/id_ed25519";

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

// Fakes keyed by input: no filesystem, network or real keys.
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

const CONFIGURED_KEY: &str = "configured-key";

struct FakeKeys {
    path: String,
    calls: Mutex<Vec<String>>,
}

impl FakeKeys {
    fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl crate::KeySource for FakeKeys {
    fn key_path(&self) -> String {
        self.calls.lock().unwrap().push(self.path.clone());
        self.path.clone()
    }
}

fn key_calls(keys: &FakeKeys) -> Vec<String> {
    keys.calls.lock().unwrap().clone()
}

fn fake_decrypt(
    armor: &str,
    path: &str,
    pass: Option<&str>,
    _keys: &dyn crate::KeySource,
) -> Result<String, DecryptError> {
    if path == "bad-path" {
        return Err(DecryptError::Failed("bad path"));
    }
    if armor.contains("needs-pass") {
        return match pass {
            Some("correct")
                if path == "good-key" || path == DEFAULT_KEY || path == CONFIGURED_KEY =>
            {
                Ok(SECRET.to_string())
            }
            Some("correct") => Err(DecryptError::Failed("key does not match this text")),
            Some(_) => Err(DecryptError::WrongPassphrase),
            None => Err(DecryptError::PassphraseRequired),
        };
    }
    if armor.contains("Zm9v") {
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

fn perform(view: &mut dyn View, action: &str, h: &Host) -> Outcome {
    view.perform(Payload(action.into()), h)
}

fn fake_compose(h: &Host, query: &str, keys: Arc<dyn crate::KeySource>) -> Box<dyn View> {
    Box::new(MessageView::compose(OPS, h.clone(), query, keys))
}

fn form(view: &dyn View) -> Form {
    match view.screen() {
        Screen::Form(f) => f.clone(),
        other => panic!("expected form, got {other:?}"),
    }
}

fn field<'a>(form: &'a Form, id: &str) -> &'a Field {
    form.fields.iter().find(|f| f.id == id).unwrap_or_else(|| {
        panic!(
            "field {id} in {:?}",
            form.fields.iter().map(|f| f.id).collect::<Vec<_>>()
        )
    })
}

fn multiline_field(form: &Form) -> &Field {
    form.fields
        .iter()
        .find(|f| matches!(f.kind, FieldKind::Multiline))
        .expect("a multiline field")
}

fn set_multiline(view: &mut dyn View, text: &str) {
    let id = multiline_field(&form(view)).id;
    view.set_field(id, text.to_string());
}

fn assert_combined_encrypt_form(view: &dyn View) {
    let form = form(view);
    assert_eq!(
        form.fields.len(),
        2,
        "combined form has username then message"
    );
    assert_eq!(form.fields[0].id, "username");
    assert!(matches!(form.fields[0].kind, FieldKind::Text));
    assert_eq!(form.fields[1].id, "message");
    assert!(
        matches!(form.fields[1].kind, FieldKind::Multiline),
        "message is multiline (streamer-masked by kind)"
    );
}

fn ensure_combined_form(view: &mut dyn View, h: &Host) {
    if !matches!(view.screen(), Screen::Form(_)) {
        view.perform(Payload("change-username".into()), h);
    }
}

fn submit_encrypt_form(child: &mut dyn View, h: &Host, login: &str, message: &str) {
    ensure_combined_form(child, h);
    child.set_field("username", login.to_string());
    child.set_field("message", message.to_string());
    child.submit(h);
}

fn fresh_encrypt_child(
    h: &Host,
    service: &Fake,
    login: &str,
    keys: &Arc<FakeKeys>,
) -> Box<dyn View> {
    let mut child = fake_compose(h, "encrypt", keys.clone());
    submit_encrypt_form(&mut *child, h, login, "hello");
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
    property(gens::vec(gens::usize_range(0..=15usize), 1..=24usize), |_, steps| {
        let service = Arc::new(Fake::default());
        let h = host(&service);
        let keys = Arc::new(FakeKeys::new(CONFIGURED_KEY));
        let mut view = super::compose_with_query(h.clone(), "", keys.clone());
        for step in steps.into_iter().chain([15]) {
            match step {
                0 => {
                    view = super::compose_with_query(h.clone(), "", keys.clone());
                    service.deliver_clipboard(Some(
                        "-----BEGIN AGE ENCRYPTED FILE-----\nZm9v".to_string(),
                    ));
                    assert_eq!(pump(&mut *view, &service), None, "partial armor never offered");
                    let partial = form(&*view);
                    assert_eq!(field(&partial, "message").value, "");
                    assert_eq!(partial.submit_title, "Review Keys");
                    assert_eq!(service.pending(), 0);
                }
                1 => {
                    // Generic launch offers complete armor; it never auto-decrypts.
                    view = super::compose_with_query(h.clone(), "", keys.clone());
                    let before = service.effect_count();
                    let calls = key_calls(&keys).len();
                    service.deliver_clipboard(Some(ARMOR_CRLF.to_string()));
                    assert_eq!(pump(&mut *view, &service), None);
                    assert_eq!(view.title(), "Encrypt Message", "generic launch stays combined");
                    let offered = form(&*view);
                    assert_eq!(field(&offered, "message").value, ARMOR_CRLF, "exact bytes offered");
                    assert_eq!(offered.submit_title, "Decrypt Message", "offer, not auto-decrypt");
                    assert_eq!(service.pending(), 0, "generic launch never auto-decrypts");
                    assert_eq!(service.effect_count(), before);
                    assert_eq!(key_calls(&keys).len(), calls, "passive offer reads no key");
                }
                2 => {
                    // A username edit is encryption intent: late armor must not
                    // fill the message or switch the submit to Decrypt.
                    view = fake_compose(&h, "", keys.clone());
                    view.set_field("username", "octocat".to_string());
                    service.deliver_clipboard(Some(ARMOR.to_string()));
                    pump(&mut *view, &service);
                    let kept = form(&*view);
                    assert_eq!(field(&kept, "message").value, "");
                    assert_eq!(kept.submit_title, "Review Keys");
                    assert_eq!(service.pending(), 0);
                    view.set_field("message", "hello".to_string());
                    view.submit(&h);
                    pump(&mut *view, &service);
                    assert!(items(&*view).iter().any(|i| i.title == "Encrypt & Copy"));
                }
                3 => {
                    let commands = ["decrypt", " Decrypt ", "\tDECRYPT\n", "dEcRyPt"];
                    let before = service.effect_count();
                    let calls = key_calls(&keys).len();
                    for (index, command) in commands.iter().enumerate() {
                        view = fake_compose(&h, command, keys.clone());
                        service.deliver_clipboard(Some(ARMOR.to_string()));
                        view.poll();
                        assert_eq!(service.pending(), 1, "{command:?} auto-starts decrypt");
                        assert_eq!(view.title(), "Decrypt Message");
                        if index + 1 < commands.len() {
                            service.drain();
                        }
                    }
                    pump(&mut *view, &service);
                    let rows = items(&*view);
                    assert_eq!(view.detail(&rows[0].key.clone()).unwrap().markdown, "normalized bytes");
                    assert_eq!(service.effect_count(), before, "copies only on request");
                    assert_eq!(
                        key_calls(&keys)[calls..],
                        commands.iter().map(|_| CONFIGURED_KEY.to_string()).collect::<Vec<_>>(),
                        "configured path on explicit decrypt"
                    );
                }
                4 => {
                    for clipboard in [
                        None,
                        Some("plain text".to_string()),
                        Some("-----BEGIN AGE ENCRYPTED FILE-----\nZm9v".to_string()),
                    ] {
                        view = fake_compose(&h, "decrypt", keys.clone());
                        service.deliver_clipboard(clipboard);
                        pump(&mut *view, &service);
                        let paste = form(&*view);
                        assert_eq!(paste.submit_title, "Decrypt Message");
                        assert!(multiline_field(&paste).value.is_empty());
                        assert!(paste.fields.iter().all(|f| f.id != "username"));
                        assert_eq!(service.pending(), 0);
                    }
                    set_multiline(&mut *view, PASS_ARMOR);
                    view.submit(&h);
                    pump(&mut *view, &service);
                    let pass_form = form(&*view);
                    assert_eq!(pass_form.fields[0].id, "passphrase", "password first");
                    assert!(pass_form.fields[0].error.is_none(), "required prompt is not an error");
                    assert_eq!(field(&pass_form, "key_path").value, CONFIGURED_KEY);
                    view.set_field("passphrase", "correct".to_string());
                    view.submit(&h);
                    pump(&mut *view, &service);
                    let rows = items(&*view);
                    assert_eq!(view.detail(&rows[0].key.clone()).unwrap().markdown, SECRET);
                }
                5 => {
                    view = fake_compose(&h, "  EnCrYpT\t", keys.clone());
                    assert_combined_encrypt_form(&*view);
                    assert_eq!(view.title(), "Encrypt Message");
                    let blank = form(&*view);
                    assert!(blank.fields.iter().all(|f| f.value.is_empty()));
                    view.submit(&h);
                    let after = form(&*view);
                    assert!(
                        after.fields.iter().any(|f| f.error.is_some()),
                        "blank combined submit errors inline"
                    );
                    assert_eq!(service.pending(), 0, "invalid form queues no lookup");
                    assert_eq!(form(&*view).submit_title, "Review Keys");
                }
                6 => {
                    let calls = key_calls(&keys).len();
                    for query in ["decryptx", "xdecrypt", "decryp", "encryptt"] {
                        view = fake_compose(&h, query, keys.clone());
                        service.deliver_clipboard(Some(ARMOR.to_string()));
                        pump(&mut *view, &service);
                        assert_eq!(view.title(), "Encrypt Message", "{query:?} is not a command");
                        assert_eq!(service.pending(), 0, "{query:?} never auto-decrypts");
                    }
                    assert_eq!(key_calls(&keys).len(), calls, "passive offers read no key");
                }
                7 => {
                    view = super::from_history(h.clone(), keys.clone(), || Some("one\r\ntwo".to_string()));
                    pump(&mut *view, &service);
                    let history_form = form(&*view);
                    assert_eq!(history_form.fields.len(), 1, "username only");
                    assert_eq!(history_form.fields[0].id, "username");
                }
                8 => {
                    view = super::from_history(h.clone(), keys.clone(), || None);
                    pump(&mut *view, &service);
                    assert_eq!(items(&*view)[0].title, "Couldn't load that text");
                    assert!(items(&*view)[0]
                        .subtitle
                        .as_deref()
                        .unwrap_or("")
                        .contains("Go back and try again."));
                }
                9 => {
                    let big = "a".repeat(MAX_PLAINTEXT_BYTES + 1);
                    view = super::from_history(h.clone(), keys.clone(), move || Some(big));
                    pump(&mut *view, &service);
                    assert_eq!(items(&*view)[0].title, "Couldn't load that text");
                    assert!(items(&*view)[0]
                        .subtitle
                        .as_deref()
                        .unwrap_or("")
                        .contains("1 MiB"));
                }
                10 => {
                    let calls = key_calls(&keys).len();
                    let history = h.latest::<Option<String>>();
                    history.request(|| Some(ARMOR.to_string()));
                    let mut hview: Box<dyn View> =
                        Box::new(MessageView::loading(OPS, h.clone(), keys.clone(), history));
                    pump(&mut *hview, &service);
                    let rows = items(&*hview);
                    assert_eq!(hview.detail(&rows[0].key.clone()).unwrap().markdown, "normalized bytes");
                    assert_eq!(key_calls(&keys)[calls..], [CONFIGURED_KEY.to_string()], "configured path on history decrypt");
                    // Run only the load job; never run the queued real decrypt.
                    view = super::from_history(h.clone(), keys.clone(), || Some(ARMOR.to_string()));
                    service.run_at(0);
                    view.poll();
                    assert_eq!(view.title(), "Decrypt Message");
                    assert_eq!(service.pending(), 1, "default decrypt queued, unrun");
                    assert_eq!(key_calls(&keys).len(), calls + 1, "queued job has not read a key");
                    drop(view);
                    service.jobs.lock().unwrap().clear();
                    view = super::compose_with_query(h.clone(), "", keys.clone());
                }
                11 => {
                    view = fake_compose(&h, "", keys.clone());
                    view.set_field("message", ARMOR_CRLF.to_string());
                    assert_eq!(form(&*view).submit_title, "Decrypt Message");
                    view.submit(&h);
                    pump(&mut *view, &service);
                    let rows = items(&*view);
                    assert_eq!(
                        view.detail(&rows[0].key.clone()).unwrap().markdown,
                        "exact bytes"
                    );
                }
                12 => {
                    for (query, label) in [("", "Review Keys"), ("decrypt", "Decrypt Message")] {
                        view = fake_compose(&h, query, keys.clone());
                        view.set_field("message", "typed by user".to_string());
                        assert_eq!(form(&*view).submit_title, label);
                        service.deliver_clipboard(Some(ARMOR.to_string()));
                        pump(&mut *view, &service);
                        let edited = form(&*view);
                        assert_eq!(field(&edited, "message").value, "typed by user", "{query:?} edited");
                        assert_eq!(edited.submit_title, label);
                        assert_eq!(service.pending(), 0);

                        view = fake_compose(&h, query, keys.clone());
                        view.submit(&h);
                        let submitted = form(&*view);
                        assert_eq!(submitted.submit_title, label, "{query:?} in error");
                        let error = field(&submitted, "message").error.clone();
                        service.deliver_clipboard(Some(ARMOR.to_string()));
                        pump(&mut *view, &service);
                        let after = form(&*view);
                        assert_eq!(field(&after, "message").value, "", "{query:?} submitted");
                        assert_eq!(field(&after, "message").error, error);
                        assert_eq!(after.submit_title, label);
                        assert_eq!(service.pending(), 0);
                    }
                }
                13 => {
                    let bad_keys = Arc::new(FakeKeys::new("bad-path"));
                    view = fake_compose(&h, "decrypt", bad_keys.clone());
                    service.deliver_clipboard(Some(ARMOR.to_string()));
                    pump(&mut *view, &service);
                    let failed = form(&*view);
                    assert_eq!(key_calls(&bad_keys), ["bad-path".to_string()]);
                    assert_eq!(failed.fields.len(), 1);
                    assert_eq!(field(&failed, "key_path").value, "bad-path");
                    assert!(field(&failed, "key_path").error.is_some());
                    view.set_field("key_path", "good-key".to_string());
                    view.submit(&h);
                    pump(&mut *view, &service);
                    assert_eq!(key_calls(&bad_keys), ["bad-path".to_string()], "retry uses the edited path");
                    let rows = items(&*view);
                    assert_eq!(view.detail(&rows[0].key.clone()).unwrap().markdown, "normalized bytes");
                }
                14 => {
                    // Cancel before worker delivery keeps the path
                    // unresolved; retry reads the configured source again.
                    // An edited path then wins over the configured one.
                    let calls = key_calls(&keys).len();
                    view = fake_compose(&h, "decrypt", keys.clone());
                    service.deliver_clipboard(Some(PASS_ARMOR.to_string()));
                    view.poll();
                    assert_eq!(service.pending(), 1, "auto decrypt queued");
                    assert_eq!(key_calls(&keys).len(), calls, "key not read on UI thread");
                    perform(&mut *view, "cancel", &h);
                    let cancelled = form(&*view);
                    assert_eq!(field(&cancelled, "key_path").value, "", "unresolved path empty");
                    assert_eq!(
                        field(&cancelled, "key_path").placeholder,
                        "Use key from Settings"
                    );
                    view.submit(&h);
                    assert_eq!(service.pending(), 2, "stale job plus retry queued");
                    service.run_at(1);
                    view.poll();
                    assert_eq!(
                        key_calls(&keys)[calls..],
                        [CONFIGURED_KEY.to_string()],
                        "retry resolves the configured path"
                    );
                    let pass_form = form(&*view);
                    assert_eq!(pass_form.fields[0].id, "passphrase");
                    assert_eq!(field(&pass_form, "key_path").value, CONFIGURED_KEY);
                    view.set_field("key_path", "bad-path".to_string());
                    view.submit(&h);
                    service.run_at(1);
                    view.poll();
                    let edited = form(&*view);
                    assert_eq!(field(&edited, "key_path").value, "bad-path", "edited path wins");
                    assert!(field(&edited, "key_path").error.is_some());
                    assert_eq!(key_calls(&keys).len(), calls + 1, "edited path reads no configured key");
                    service.run_at(0);
                    view.poll();
                    assert_eq!(
                        field(&form(&*view), "key_path").value,
                        "bad-path",
                        "stale job changes nothing"
                    );
                    assert_eq!(service.pending(), 0);
                }
                _ => {
                    // Oversize clipboard armor in decrypt mode errors inline;
                    // poll() must report the change so it is redrawn.
                    view = fake_compose(&h, "decrypt", keys.clone());
                    let big_armor = format!(
                        "-----BEGIN AGE ENCRYPTED FILE-----\n{}\n-----END AGE ENCRYPTED FILE-----",
                        "a".repeat(MAX_ARMOR_BYTES)
                    );
                    service.deliver_clipboard(Some(big_armor));
                    assert!(view.poll(), "oversize clipboard error is a change");
                    let paste = form(&*view);
                    let message = multiline_field(&paste);
                    assert_eq!(message.value, "");
                    assert_eq!(message.error.as_deref(), Some("Encrypted text exceeds the 4 MiB limit"));
                    assert_eq!(service.pending(), 0);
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
    property(gens::vec(gens::usize_range(0..=9usize), 1..=24usize), |_, steps| {
        let service = Arc::new(Fake::default());
        let h = host(&service);
        let keys = Arc::new(FakeKeys::new(CONFIGURED_KEY));
        let mut child: Box<dyn View> = fake_compose(&h, "encrypt", keys.clone());
        child.set_field("message", "hello".to_string());
        for step in steps.into_iter().chain([9]) {
            match step {
                0 => {
                    ensure_combined_form(&mut *child, &h);
                    child.set_field("username", "-bad--name".to_string());
                    child.set_field("message", "hello".to_string());
                    child.submit(&h);
                    let bad = form(&*child);
                    assert!(field(&bad, "username").error.is_some());
                    assert_eq!(service.pending(), 0, "invalid username queues no lookup");
                }
                1 => {
                    ensure_combined_form(&mut *child, &h);
                    child.set_field("username", SECRET.to_string());
                    child.set_field("message", "hello".to_string());
                    child.submit(&h);
                    let secret_name = form(&*child);
                    let err = field(&secret_name, "username").error.clone().unwrap();
                    assert!(!err.contains(SECRET), "error never echoes the message");
                    child.set_field("username", "octocat".to_string());
                    child.set_field("message", String::new());
                    child.submit(&h);
                    assert!(field(&form(&*child), "message").error.is_some());
                    assert_eq!(service.pending(), 0);
                    child.set_field("message", "a".repeat(MAX_PLAINTEXT_BYTES + 1));
                    child.submit(&h);
                    let too_big = form(&*child);
                    assert!(field(&too_big, "message").error.is_some(), "1 MiB cap inline");
                    assert_eq!(service.pending(), 0);
                }
                2 => {
                    submit_encrypt_form(&mut *child, &h, "octocat", SECRET);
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
                        perform(&mut *child, "confirm", &h);
                        pump(&mut *child, &service);
                        assert_eq!(service.effect_count(), before + 1);
                    }
                }
                4 => {
                    let mut stale = fake_compose(&h, "encrypt", keys.clone());
                    submit_encrypt_form(&mut *stale, &h, "octocat", SECRET);
                    let before = service.effect_count();
                    perform(&mut *stale, "cancel", &h);
                    pump(&mut *stale, &service);
                    let back = form(&*stale);
                    assert_combined_encrypt_form(&*stale);
                    assert_eq!(field(&back, "username").value, "octocat");
                    assert_eq!(field(&back, "message").value, SECRET);
                    assert_eq!(service.effect_count(), before, "cancelled lookup emits nothing");
                }
                5 => {
                    let mut failing = fresh_encrypt_child(&h, &service, "failuser", &keys);
                    assert_eq!(items(&*failing)[0].title, "Key lookup failed");
                    perform(&mut *failing, "retry-lookup", &h);
                    pump(&mut *failing, &service);
                    assert_eq!(items(&*failing)[0].title, "Key lookup failed");
                    perform(&mut *failing, "change-username", &h);
                    let back = form(&*failing);
                    assert_eq!(field(&back, "username").value, "failuser");
                    assert_eq!(field(&back, "message").value, "hello");
                }
                6 => {
                    let mut failing = fresh_encrypt_child(&h, &service, "encfail", &keys);
                    perform(&mut *failing, "confirm", &h);
                    pump(&mut *failing, &service);
                    assert_eq!(items(&*failing)[0].title, "Encryption failed");
                    perform(&mut *failing, "confirm", &h);
                    pump(&mut *failing, &service);
                    assert_eq!(items(&*failing)[0].title, "Encryption failed");
                    perform(&mut *failing, "change-username", &h);
                    assert!(matches!(failing.screen(), Screen::Form(_)));
                }
                7 => {
                    let mut dec: Box<dyn View> =
                        Box::new(MessageView::decrypt(PASS_ARMOR.to_string(), OPS, Arc::new(String::new())));
                    let path_form = form(&*dec);
                    assert_eq!(field(&path_form, "key_path").value, DEFAULT_KEY);
                    dec.set_field("key_path", String::new());
                    dec.submit(&h);
                    let empty = form(&*dec);
                    assert!(field(&empty, "key_path").error.is_some());
                    assert_eq!(service.pending(), 0);
                    dec.set_field("key_path", "bad-path".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    let failed = form(&*dec);
                    assert!(
                        field(&failed, "key_path").error.is_some(),
                        "key failure is an inline path error, not a dead end"
                    );
                    assert!(failed.fields.iter().all(|f| f.id != "passphrase"));
                    dec.set_field("key_path", "good-key".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    let pass_form = form(&*dec);
                    assert_eq!(pass_form.fields[0].id, "passphrase", "password first");
                    assert!(pass_form.fields[0].error.is_none(), "required prompt has no error");
                    assert!(matches!(pass_form.fields[0].kind, FieldKind::Password));
                    assert_eq!(field(&pass_form, "key_path").value, "good-key");
                    dec.set_field("key_path", "other-key".to_string());
                    let reset = form(&*dec);
                    assert_eq!(reset.fields.len(), 1, "path edit resets passphrase need");
                    dec.set_field("key_path", "good-key".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    dec.set_field("passphrase", WRONG_PASS.to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    let wrong = form(&*dec);
                    assert_eq!(wrong.fields[0].id, "passphrase", "wrong passphrase retries in-form");
                    assert!(matches!(wrong.fields[0].kind, FieldKind::Password));
                    assert!(wrong.fields[0].error.is_some(), "inline error on failure");
                    assert_eq!(wrong.fields[0].value, "", "passphrase cleared after failure");
                    assert_eq!(field(&wrong, "key_path").value, "good-key");
                    dec.set_field("passphrase", "correct".to_string());
                    let before = service.effect_count();
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    assert_eq!(service.effect_count(), before, "decrypt result copies only on request");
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
                    let mut dec: Box<dyn View> =
                        Box::new(MessageView::decrypt(PASS_ARMOR.to_string(), OPS, Arc::new(String::new())));
                    dec.set_field("key_path", "good-key".to_string());
                    dec.submit(&h);
                    drop(dec);
                    service.drain();
                    assert_eq!(service.effect_count(), before, "dismissal emits nothing");
                }
                9 => {
                    // Correct passphrase, nonmatching key: key_path error,
                    // no passphrase prompt; fixing the path prompts again.
                    let mut dec: Box<dyn View> =
                        Box::new(MessageView::decrypt(PASS_ARMOR.to_string(), OPS, Arc::new(String::new())));
                    dec.set_field("key_path", "other-key".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    dec.set_field("passphrase", "correct".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    let failed = form(&*dec);
                    assert_eq!(failed.fields.len(), 1, "no passphrase prompt for a nonmatching key");
                    assert_eq!(failed.fields[0].id, "key_path");
                    assert!(failed.fields[0].error.is_some());
                    dec.set_field("key_path", "good-key".to_string());
                    dec.submit(&h);
                    pump(&mut *dec, &service);
                    let prompt = form(&*dec);
                    assert_eq!(prompt.fields[0].id, "passphrase");
                    assert!(prompt.fields[0].error.is_none());
                }
                _ => {}
            }
            assert_no_secrets(&*child);
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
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
            let keys = Arc::new(FakeKeys::new(CONFIGURED_KEY));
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
                let mut child = fake_compose(&h, "encrypt", keys.clone());
                child.set_field("message", "hello".to_string());
                child.set_field("username", "alice".to_string());
                child.submit(&h);
                perform(&mut *child, "cancel", &h);
                child.set_field("username", login_b.to_string());
                child.set_field("message", "hello".to_string());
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
    let mut dec: Box<dyn View> = Box::new(MessageView::decrypt(
        PASS_ARMOR.to_string(),
        OPS,
        Arc::new(String::new()),
    ));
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
    let newest = form(&*dec);
    assert_eq!(newest.fields[0].id, "passphrase");
    assert!(
        newest.fields[0].error.is_none(),
        "required prompt has no error"
    );
    assert!(matches!(newest.fields[0].kind, FieldKind::Password));
    service.run_at(0);
    dec.poll();
    let stale = form(&*dec);
    assert_eq!(
        stale.fields[0].id, "passphrase",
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
        "message-compose-masked",
        "message-paste",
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
