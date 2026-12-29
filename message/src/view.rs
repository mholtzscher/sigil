use sigil_core::{
    Action, Clip, Detail, Effect, Field, Form, Host, Icon, Item, ItemKey, Latest, Metadata,
    Outcome, Payload, Screen, Section, View,
};
use std::sync::mpsc::{self, Receiver};

use crate::crypto::{DecryptError, MAX_ARMOR_BYTES, MAX_PLAINTEXT_BYTES, Recipient};
use crate::is_armored;
use zeroize::Zeroize;

mod fixture;
#[cfg(test)]
mod tests;

pub use self::fixture::fixture;

use crate::DEFAULT_KEY_PATH;
use std::sync::Arc;

/// External crypto operations. Production uses crypto.rs; tests and fixtures
/// substitute fakes so no network or user key is ever touched.
type DecryptFn =
    fn(&str, &str, Option<&str>, &dyn crate::KeySource) -> Result<String, DecryptError>;

#[derive(Clone, Copy)]
struct Ops {
    lookup: fn(&str) -> Result<Recipient, &'static str>,
    encrypt: fn(&Recipient, &str) -> Result<String, &'static str>,
    decrypt: DecryptFn,
}

const REAL_OPS: Ops = Ops {
    lookup: crate::crypto::lookup,
    encrypt: crate::crypto::encrypt,
    decrypt: crate::crypto::decrypt_with_keys,
};

pub fn compose_with_query(
    host: Host,
    query: &str,
    keys: Arc<dyn crate::KeySource>,
) -> Box<dyn View> {
    Box::new(MessageView::compose(REAL_OPS, host, query, keys))
}

pub fn from_history(
    host: Host,
    keys: Arc<dyn crate::KeySource>,
    load: impl FnOnce() -> Option<String> + Send + 'static,
) -> Box<dyn View> {
    let history = host.latest::<Option<String>>();
    history.request(load);
    Box::new(MessageView::loading(REAL_OPS, host, keys, history))
}

/// A pending clipboard read carrying the host that issued it, so an arrival
/// can start work without any optional-host fallback. Dropped on first edit.
struct PendingClipboard {
    rx: Receiver<Option<String>>,
    host: Host,
}

impl PendingClipboard {
    fn request(host: &Host) -> Self {
        let (tx, rx) = mpsc::channel();
        let wake = host.clone();
        host.read_clipboard_text(move |text| {
            if tx.send(text).is_ok() {
                wake.wake();
            }
        });
        Self {
            rx,
            host: host.clone(),
        }
    }
}

/// Zeroize then clear a passphrase buffer; plain clear() leaves bytes behind.
fn wipe(passphrase: &mut String) {
    passphrase.zeroize();
    passphrase.clear();
}

fn payload(action: &str) -> Payload {
    Payload(action.into())
}

fn too_large(text: &str) -> Option<&'static str> {
    if is_armored(text) {
        (text.len() > MAX_ARMOR_BYTES).then_some("Encrypted text exceeds the 4 MiB limit")
    } else {
        (text.len() > MAX_PLAINTEXT_BYTES).then_some("Shorten the message to 1 MiB or less")
    }
}

/// The three draft-form modes sharing one combined state.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InputMode {
    /// Clipboard History plaintext: username field only, exact bytes hidden.
    History,
    /// Generic/explicit-encrypt launch: username then message fields.
    Combined,
    /// Explicit decrypt: message field only, never sent to GitHub.
    DecryptOnly,
}

enum JobDone {
    Lookup(Result<Recipient, String>),
    Encrypted(Result<String, String>, Recipient),
}

enum EncryptPhase {
    Username,
    LookingUp,
    Keys {
        recipient: Recipient,
    },
    Encrypting(Host),
    Ready,
    LookupError(String),
    EncryptError {
        message: String,
        recipient: Recipient,
    },
}

struct Encrypt {
    /// Message field value, or the exact history bytes in History mode.
    plaintext: String,
    mode: InputMode,
    message_error: Option<String>,
    clipboard: Option<PendingClipboard>,
    username: String,
    username_error: Option<String>,
    phase: EncryptPhase,
    job: Option<Latest<JobDone>>,
}

impl Encrypt {
    fn start_lookup(&mut self, host: &Host, ops: Ops) {
        self.phase = EncryptPhase::LookingUp;
        self.username_error = None;
        let login = self.username.clone();
        let lookup = ops.lookup;
        self.job
            .get_or_insert_with(|| host.latest::<JobDone>())
            .request(move || JobDone::Lookup(lookup(&login).map_err(|e| e.to_string())));
    }

    fn start_encrypt(&mut self, host: &Host, ops: Ops) {
        let phase = std::mem::replace(&mut self.phase, EncryptPhase::Username);
        let recipient = match phase {
            EncryptPhase::Keys { recipient } => recipient,
            EncryptPhase::EncryptError { recipient, .. } => recipient,
            other => {
                self.phase = other;
                return;
            }
        };
        self.phase = EncryptPhase::Encrypting(host.clone());
        let plaintext = self.plaintext.clone();
        let encrypt = ops.encrypt;
        self.job
            .get_or_insert_with(|| host.latest::<JobDone>())
            .request(move || {
                let result = encrypt(&recipient, &plaintext).map_err(|e| e.to_string());
                JobDone::Encrypted(result, recipient)
            });
    }

    fn shows_message(&self) -> bool {
        self.mode != InputMode::History
    }

    fn decrypting(&self) -> bool {
        match self.mode {
            InputMode::DecryptOnly => true,
            InputMode::Combined => is_armored(&self.plaintext),
            InputMode::History => false,
        }
    }

    fn back_to_username(&mut self) {
        if let Some(job) = &self.job {
            job.cancel();
        }
        self.phase = EncryptPhase::Username;
        self.username_error = None;
    }
}

enum DecryptPhase {
    Path,
    Decrypting,
    Result { plaintext: String },
}

struct Decrypt {
    armor: String,
    /// None = unresolved configured (Settings) path; Some = typed/resolved.
    key_path: Option<String>,
    path_error: Option<String>,
    passphrase: String,
    passphrase_error: Option<String>,
    passphrase_needed: bool,
    phase: DecryptPhase,
    job: Option<Latest<(String, Result<String, DecryptError>)>>,
}

impl Decrypt {
    fn start(&mut self, host: &Host, ops: Ops, keys: Arc<dyn crate::KeySource>) {
        if let Some(path) = &mut self.key_path {
            *path = path.trim().to_string();
        }
        let field_path = self.key_path.clone();
        let passphrase = if self.passphrase_needed && !self.passphrase.is_empty() {
            Some(std::mem::take(&mut self.passphrase))
        } else {
            wipe(&mut self.passphrase);
            None
        };
        self.path_error = None;
        self.passphrase_error = None;
        self.phase = DecryptPhase::Decrypting;
        let armor = self.armor.clone();
        let decrypt = ops.decrypt;
        self.job
            .get_or_insert_with(|| host.latest::<(String, Result<String, DecryptError>)>())
            .request(move || {
                // First explicit default decrypt resolves the configured
                // path on this worker (never the UI thread); followups
                // retain the chosen path from the field.
                let path = field_path.unwrap_or_else(|| keys.key_path());
                let result = decrypt(&armor, &path, passphrase.as_deref(), &*keys);
                if let Some(mut owned) = passphrase {
                    owned.zeroize();
                }
                (path, result)
            });
    }
}

enum Stage {
    Loading {
        history: Latest<Option<String>>,
        host: Host,
    },
    LoadFailed(String),
    Encrypt(Box<Encrypt>),
    Decrypt(Box<Decrypt>),
}

/// One shared view whose stage carries its own data and background job.
/// Titles, subtitles and HUDs never contain the message, armor or passphrase;
/// decrypted plaintext appears only in the decrypt result detail.
struct MessageView {
    stage: Stage,
    ops: Ops,
    keys: Arc<dyn crate::KeySource>,
    sections: Vec<Section>,
}

impl MessageView {
    /// Generic/explicit entry. Explicit "decrypt" (trimmed, case-insensitive)
    /// starts the paste form and auto-decrypts complete clipboard armor on
    /// arrival; explicit "encrypt" ignores the clipboard; anything else is
    /// the combined form with an optional armor clipboard offer.
    fn compose(ops: Ops, host: Host, query: &str, keys: Arc<dyn crate::KeySource>) -> Self {
        let word = query.trim();
        let explicit_decrypt = word.eq_ignore_ascii_case("decrypt");
        let explicit_encrypt = word.eq_ignore_ascii_case("encrypt");
        let clipboard = if explicit_encrypt {
            None
        } else {
            Some(PendingClipboard::request(&host))
        };
        let mode = if explicit_decrypt {
            InputMode::DecryptOnly
        } else {
            InputMode::Combined
        };
        Self::draft(mode, String::new(), clipboard, ops, keys)
    }

    fn loading(
        ops: Ops,
        host: Host,
        keys: Arc<dyn crate::KeySource>,
        history: Latest<Option<String>>,
    ) -> Self {
        let mut view = Self {
            stage: Stage::Loading { history, host },
            ops,
            keys,
            sections: Vec::new(),
        };
        view.rebuild();
        view
    }

    fn draft(
        mode: InputMode,
        plaintext: String,
        clipboard: Option<PendingClipboard>,
        ops: Ops,
        keys: Arc<dyn crate::KeySource>,
    ) -> Self {
        let mut view = Self {
            stage: Stage::Encrypt(Box::new(Encrypt {
                plaintext,
                mode,
                message_error: None,
                clipboard,
                username: String::new(),
                username_error: None,
                phase: EncryptPhase::Username,
                job: None,
            })),
            ops,
            keys,
            sections: Vec::new(),
        };
        view.rebuild();
        view
    }

    /// Manual decrypt path fallback form (no auto-start).
    fn decrypt(armor: String, ops: Ops, keys: Arc<dyn crate::KeySource>) -> Self {
        let mut view = Self {
            stage: Stage::Decrypt(Box::new(Decrypt {
                armor,
                key_path: Some(DEFAULT_KEY_PATH.to_string()),
                path_error: None,
                passphrase: String::new(),
                passphrase_error: None,
                passphrase_needed: false,
                phase: DecryptPhase::Path,
                job: None,
            })),
            ops,
            keys,
            sections: Vec::new(),
        };
        view.rebuild();
        view
    }

    /// Decrypt stage that immediately tries the configured default path.
    fn auto_decrypt(armor: String, ops: Ops, host: &Host, keys: Arc<dyn crate::KeySource>) -> Self {
        let mut view = Self::decrypt(armor, ops, keys.clone());
        if let Stage::Decrypt(d) = &mut view.stage {
            d.key_path = None;
            d.start(host, ops, keys);
        }
        view.rebuild();
        view
    }

    fn rebuild(&mut self) {
        self.sections.clear();
        let items: Vec<Item> = match &self.stage {
            Stage::LoadFailed(message) => vec![
                sym_item(
                    "error",
                    "Couldn't load that text",
                    Action::new("Back", Effect::Pop),
                    "warning",
                    "Message",
                )
                .subtitle(message.clone()),
            ],
            Stage::Loading { .. } => vec![sym_item(
                "loading",
                "Loading message…",
                Action::new("Close", Effect::Close),
                "terminal",
                "Message",
            )],
            Stage::Encrypt(e) => match &e.phase {
                EncryptPhase::Username => Vec::new(),
                EncryptPhase::LookingUp => vec![
                    key_item(
                        "status",
                        "Looking up keys…",
                        Action::new("Cancel", payload("cancel")),
                        "Recipient",
                    )
                    .subtitle(format!("@{}", e.username)),
                ],
                EncryptPhase::Keys { recipient } => {
                    let keys = recipient.fingerprints.len();
                    vec![
                        // Public GitHub login/keys: reviewable even in streamer mode.
                        Item::new(
                            "confirm",
                            "Encrypt & Copy",
                            Action::new("Encrypt & Copy", payload("confirm")),
                        )
                        .icon(Icon::Symbol("key"))
                        .subtitle(format!(
                            "@{} · {} supported key{}",
                            recipient.login,
                            keys,
                            if keys == 1 { "" } else { "s" }
                        )),
                        key_item(
                            "change",
                            "Use a Different Username",
                            Action::new("Use a Different Username", payload("change-username")),
                            "Recipient",
                        ),
                    ]
                }
                EncryptPhase::Encrypting(_) => vec![key_item(
                    "status",
                    "Encrypting…",
                    Action::new("Cancel", payload("cancel")),
                    "Recipient",
                )],
                EncryptPhase::Ready => vec![sym_item(
                    "ready",
                    "Encrypted message",
                    Action::new("Close", Effect::Close),
                    "key",
                    "Encrypted message",
                )],
                EncryptPhase::LookupError(message) => vec![error_item(
                    "error",
                    "Key lookup failed",
                    message,
                    Action::new("Try Again", payload("retry-lookup")),
                    Action::new("Change Username", payload("change-username")),
                )],
                EncryptPhase::EncryptError { message, .. } => vec![error_item(
                    "error",
                    "Encryption failed",
                    message,
                    Action::new("Try Again", payload("confirm")),
                    Action::new("Change Username", payload("change-username")),
                )],
            },
            Stage::Decrypt(d) => match &d.phase {
                DecryptPhase::Path => Vec::new(),
                DecryptPhase::Decrypting => vec![key_item(
                    "status",
                    "Decrypting…",
                    Action::new("Cancel", payload("cancel")),
                    "Encrypted message",
                )],
                DecryptPhase::Result { .. } => vec![
                    sym_item(
                        "copy",
                        "Copy Plaintext",
                        Action::new("Copy Plaintext", payload("copy")),
                        "key",
                        "Decrypted message",
                    )
                    .subtitle("Decrypted locally")
                    .action(Action::new("Close", Effect::Close)),
                ],
            },
        };
        if !items.is_empty() {
            self.sections.push(Section { title: None, items });
        }
    }
}

fn sym_item(key: &str, title: &str, action: Action, icon: &'static str, label: &str) -> Item {
    Item::new(key, title, action)
        .icon(Icon::Symbol(icon))
        .sensitive(label)
}

fn key_item(key: &str, title: &str, action: Action, label: &str) -> Item {
    sym_item(key, title, action, "key", label)
}

fn error_item(key: &str, title: &str, message: &str, action: Action, secondary: Action) -> Item {
    Item::new(key, title, action)
        .subtitle(message.to_string())
        .icon(Icon::Symbol("warning"))
        .sensitive("Message")
        .action(secondary)
}

impl View for MessageView {
    fn title(&self) -> &str {
        match &self.stage {
            Stage::Loading { .. } | Stage::LoadFailed(_) => "Message",
            Stage::Decrypt(_) => "Decrypt Message",
            Stage::Encrypt(e) => {
                if e.mode == InputMode::DecryptOnly && matches!(e.phase, EncryptPhase::Username) {
                    "Decrypt Message"
                } else {
                    "Encrypt Message"
                }
            }
        }
    }

    fn placeholder(&self) -> &str {
        ""
    }

    fn set_field(&mut self, id: &str, value: String) {
        match &mut self.stage {
            Stage::Encrypt(e) if id == "username" => {
                e.username = value;
                e.username_error = None;
                e.clipboard = None;
            }
            Stage::Encrypt(e) if id == "message" && e.shows_message() => {
                e.plaintext = value;
                e.message_error = None;
                e.clipboard = None;
            }
            Stage::Decrypt(d) => match id {
                "key_path" => {
                    d.key_path = Some(value);
                    d.path_error = None;
                    // A different key may not need the passphrase.
                    d.passphrase_needed = false;
                    wipe(&mut d.passphrase);
                    d.passphrase_error = None;
                }
                "passphrase" => {
                    d.passphrase = value;
                    d.passphrase_error = None;
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn submit(&mut self, host: &Host) -> Outcome {
        match &mut self.stage {
            Stage::Encrypt(e) if matches!(e.phase, EncryptPhase::Username) => {
                // A delayed read must not replace even a rejected submission.
                e.clipboard = None;
                if e.shows_message() {
                    let error = if e.plaintext.is_empty() {
                        Some(if e.mode == InputMode::DecryptOnly {
                            "Paste an encrypted message"
                        } else {
                            "Enter a message"
                        })
                    } else if e.mode == InputMode::DecryptOnly && !is_armored(&e.plaintext) {
                        Some("That doesn't look like an encrypted message")
                    } else {
                        too_large(&e.plaintext)
                    };
                    if let Some(error) = error {
                        e.message_error = Some(error.to_string());
                        return Outcome::Done(Vec::new());
                    }
                    if e.decrypting() {
                        *self = Self::auto_decrypt(
                            std::mem::take(&mut e.plaintext),
                            self.ops,
                            host,
                            self.keys.clone(),
                        );
                        return Outcome::Done(Vec::new());
                    }
                }
                match crate::crypto::valid_login(&e.username) {
                    Ok(login) => {
                        e.username = login;
                        e.start_lookup(host, self.ops);
                    }
                    Err(message) => e.username_error = Some(message.to_string()),
                }
            }
            Stage::Decrypt(d) => {
                if !matches!(d.phase, DecryptPhase::Path) {
                    return Outcome::Done(Vec::new());
                }
                if matches!(&d.key_path, Some(p) if p.trim().is_empty()) {
                    d.path_error = Some("Enter the path to your SSH private key".to_string());
                } else if d.passphrase_needed && d.passphrase.is_empty() {
                    d.passphrase_error = Some("Enter the passphrase for this key".to_string());
                } else {
                    d.start(host, self.ops, self.keys.clone());
                }
            }
            Stage::Loading { .. } | Stage::LoadFailed(_) | Stage::Encrypt(_) => {}
        }
        self.rebuild();
        Outcome::Done(Vec::new())
    }

    fn screen(&self) -> Screen<'_> {
        match &self.stage {
            Stage::Loading { .. } | Stage::LoadFailed(_) => Screen::List {
                sections: &self.sections,
            },
            Stage::Encrypt(e) => {
                if matches!(e.phase, EncryptPhase::Username) {
                    let mut fields = Vec::new();
                    if e.mode != InputMode::DecryptOnly {
                        let mut username = Field::text("username", "GitHub username")
                            .value(e.username.clone())
                            .placeholder("octocat");
                        username.error = e.username_error.clone();
                        fields.push(username);
                    }
                    if e.shows_message() {
                        let (label, hint) = if e.mode == InputMode::DecryptOnly {
                            ("Encrypted message", "Paste the encrypted message…")
                        } else {
                            ("Message", "Type or paste a message…")
                        };
                        let mut message = Field::multiline("message", label)
                            .value(e.plaintext.clone())
                            .placeholder(hint);
                        message.error = e.message_error.clone();
                        fields.push(message);
                    }
                    let submit_title = if e.decrypting() {
                        "Decrypt Message"
                    } else {
                        "Review Keys"
                    };
                    Screen::Form(Form {
                        fields,
                        submit_title: submit_title.to_string(),
                    })
                } else {
                    Screen::List {
                        sections: &self.sections,
                    }
                }
            }
            Stage::Decrypt(d) => {
                if matches!(d.phase, DecryptPhase::Path) {
                    let mut path = Field::text("key_path", "SSH private key path")
                        .value(d.key_path.clone().unwrap_or_default())
                        .placeholder(if d.key_path.is_none() {
                            "Use key from Settings"
                        } else {
                            DEFAULT_KEY_PATH
                        });
                    path.error = d.path_error.clone();
                    // Passphrase first so it takes focus when it is needed.
                    let fields = if d.passphrase_needed {
                        let mut pass = Field::password("passphrase", "Key passphrase")
                            .value(d.passphrase.clone())
                            .placeholder("Passphrase");
                        pass.error = d.passphrase_error.clone();
                        vec![pass, path]
                    } else {
                        vec![path]
                    };
                    Screen::Form(Form {
                        fields,
                        submit_title: if d.passphrase_needed {
                            "Decrypt Message".to_string()
                        } else {
                            "Continue".to_string()
                        },
                    })
                } else {
                    Screen::List {
                        sections: &self.sections,
                    }
                }
            }
        }
    }

    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        match (&self.stage, key.as_str()) {
            (Stage::LoadFailed(message), _) => Some(Detail {
                markdown: message.clone(),
                image: None,
                metadata: Vec::new(),
            }),
            (Stage::Loading { .. }, _) => Some(Detail {
                markdown: "Loading…".to_string(),
                image: None,
                metadata: Vec::new(),
            }),
            (Stage::Encrypt(e), "confirm") => {
                let EncryptPhase::Keys { recipient } = &e.phase else {
                    return None;
                };
                let prints = recipient.fingerprints.join("\n");
                Some(Detail {
                    markdown: format!(
                        "Encrypt for @{} using {} supported SSH key{}.\n\n{prints}\n\nOnly the encrypted message is copied.",
                        recipient.login,
                        recipient.fingerprints.len(),
                        if recipient.fingerprints.len() == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ),
                    image: None,
                    metadata: vec![
                        Metadata::new("GitHub", format!("@{}", recipient.login)),
                        Metadata::new("Supported keys", recipient.fingerprints.len().to_string()),
                    ],
                })
            }
            (Stage::Encrypt(e), "error") => {
                let message = match &e.phase {
                    EncryptPhase::LookupError(m) => m,
                    EncryptPhase::EncryptError { message, .. } => message,
                    _ => return None,
                };
                Some(Detail {
                    markdown: format!("{message}. Try again, or change the username."),
                    image: None,
                    metadata: Vec::new(),
                })
            }
            (Stage::Decrypt(d), "copy") => {
                let DecryptPhase::Result { plaintext } = &d.phase else {
                    return None;
                };
                Some(Detail {
                    markdown: plaintext.clone(),
                    image: None,
                    metadata: Vec::new(),
                })
            }
            _ => None,
        }
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        match &mut self.stage {
            Stage::Loading { history, host } => {
                if let Some(loaded) = history.take() {
                    changed = true;
                    let ops = self.ops;
                    let host = host.clone();
                    match loaded {
                        None => {
                            self.stage = Stage::LoadFailed("Go back and try again.".to_string());
                        }
                        Some(text) => match too_large(&text) {
                            Some(message) => {
                                self.stage = Stage::LoadFailed(message.to_string());
                            }
                            None if is_armored(&text) => {
                                *self = Self::auto_decrypt(text, ops, &host, self.keys.clone());
                            }
                            None => {
                                *self = Self::draft(
                                    InputMode::History,
                                    text,
                                    None,
                                    ops,
                                    self.keys.clone(),
                                );
                            }
                        },
                    }
                }
            }
            Stage::LoadFailed(_) => {}
            Stage::Encrypt(e) => {
                if matches!(e.phase, EncryptPhase::Username)
                    && let Some(pending) = e.clipboard.take()
                {
                    match pending.rx.try_recv() {
                        Ok(Some(text)) if is_armored(&text) => match too_large(&text) {
                            Some(message) => {
                                e.message_error = Some(message.to_string());
                                changed = true;
                            }
                            None if e.mode == InputMode::DecryptOnly => {
                                *self = Self::auto_decrypt(
                                    text,
                                    self.ops,
                                    &pending.host,
                                    self.keys.clone(),
                                );
                                return true;
                            }
                            None => {
                                e.plaintext = text;
                                changed = true;
                            }
                        },
                        Err(mpsc::TryRecvError::Empty) => e.clipboard = Some(pending),
                        Ok(_) | Err(mpsc::TryRecvError::Disconnected) => {}
                    }
                }
                if let Some(job) = &e.job
                    && let Some(done) = job.take()
                {
                    match (&e.phase, done) {
                        (EncryptPhase::LookingUp, JobDone::Lookup(Ok(r))) => {
                            e.phase = EncryptPhase::Keys { recipient: r }
                        }
                        (EncryptPhase::LookingUp, JobDone::Lookup(Err(m))) => {
                            e.phase = EncryptPhase::LookupError(m)
                        }
                        (EncryptPhase::Encrypting(host), JobDone::Encrypted(Ok(armor), _)) => {
                            // Only a live, still-confirmed view can deliver the copy.
                            host.emit(vec![Effect::Copy(Clip::text(armor))]);
                            e.plaintext.clear();
                            e.phase = EncryptPhase::Ready;
                        }
                        (EncryptPhase::Encrypting(_), JobDone::Encrypted(Err(m), r)) => {
                            e.phase = EncryptPhase::EncryptError {
                                message: m,
                                recipient: r,
                            };
                        }
                        _ => {}
                    }
                    changed = true;
                }
            }
            Stage::Decrypt(d) => {
                if let Some(job) = &d.job
                    && let Some((path, result)) = job.take()
                {
                    d.key_path = Some(path);
                    match result {
                        Ok(plaintext) => {
                            d.armor.clear();
                            d.phase = DecryptPhase::Result { plaintext };
                        }
                        Err(error) => {
                            wipe(&mut d.passphrase);
                            d.phase = DecryptPhase::Path;
                            d.passphrase_needed = false;
                            d.passphrase_error = None;
                            d.path_error = None;
                            match error {
                                // Not an error: the password field simply appears.
                                DecryptError::PassphraseRequired => {
                                    d.passphrase_needed = true;
                                }
                                DecryptError::WrongPassphrase => {
                                    d.passphrase_needed = true;
                                    d.passphrase_error =
                                        Some("Wrong passphrase for that SSH key".to_string());
                                }
                                DecryptError::Failed(message) => {
                                    d.path_error = Some(message.to_string());
                                }
                            }
                        }
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.rebuild();
        }
        changed
    }

    fn perform(&mut self, p: Payload, host: &Host) -> Outcome {
        match &mut self.stage {
            Stage::Loading { .. } | Stage::LoadFailed(_) => {
                return hud_done("Choose an available action");
            }
            Stage::Encrypt(e) => match p.0.as_ref() {
                "confirm" => e.start_encrypt(host, self.ops),
                "retry-lookup" => {
                    if matches!(e.phase, EncryptPhase::LookupError(_)) {
                        e.start_lookup(host, self.ops);
                    }
                }
                "cancel" => e.back_to_username(),
                "change-username" => e.back_to_username(),
                _ => return hud_done("Choose an available action"),
            },
            Stage::Decrypt(d) => match p.0.as_ref() {
                "copy" => {
                    if let DecryptPhase::Result { plaintext } = &d.phase {
                        return Outcome::Done(vec![Effect::Copy(Clip::text(plaintext.clone()))]);
                    }
                    return hud_done("Choose an available action");
                }
                "cancel" => {
                    if let Some(job) = &d.job {
                        job.cancel();
                    }
                    wipe(&mut d.passphrase);
                    d.phase = DecryptPhase::Path;
                }
                _ => return hud_done("Choose an available action"),
            },
        }
        self.rebuild();
        Outcome::Done(Vec::new())
    }
}

fn hud_done(message: &str) -> Outcome {
    Outcome::Done(vec![Effect::Hud(message.to_string())])
}
