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

const DEFAULT_KEY_PATH: &str = "~/.ssh/id_ed25519";

/// External crypto operations. Production uses crypto.rs; tests and fixtures
/// substitute fakes so no network or user key is ever touched.
#[derive(Clone, Copy)]
struct Ops {
    lookup: fn(&str) -> Result<Recipient, &'static str>,
    encrypt: fn(&Recipient, &str) -> Result<String, &'static str>,
    decrypt: fn(&str, &str, Option<&str>) -> Result<String, DecryptError>,
}

const REAL_OPS: Ops = Ops {
    lookup: crate::crypto::lookup,
    encrypt: crate::crypto::encrypt,
    decrypt: crate::crypto::decrypt,
};

pub fn compose(host: Host) -> Box<dyn View> {
    let (tx, rx) = mpsc::channel();
    let wake = host.clone();
    host.read_clipboard_text(move |text| {
        if tx.send(text).is_ok() {
            wake.wake();
        }
    });
    Box::new(MessageView::compose(REAL_OPS, Some(rx), None))
}

pub fn from_history(
    host: Host,
    load: impl FnOnce() -> Option<String> + Send + 'static,
) -> Box<dyn View> {
    let history = host.latest::<Option<String>>();
    history.request(load);
    Box::new(MessageView::compose(REAL_OPS, None, Some(history)))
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

struct Compose {
    text: String,
    edited: bool,
    clipboard: Option<Receiver<Option<String>>>,
    history: Option<Latest<Option<String>>>,
    query: Option<String>,
    error: Option<String>,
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
    plaintext: String,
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
    Error(String),
}

struct Decrypt {
    armor: String,
    key_path: String,
    path_error: Option<String>,
    passphrase: String,
    passphrase_error: Option<String>,
    passphrase_needed: bool,
    phase: DecryptPhase,
    job: Option<Latest<Result<String, DecryptError>>>,
}

impl Decrypt {
    fn start(&mut self, host: &Host, ops: Ops) {
        self.key_path = self.key_path.trim().to_string();
        let path = self.key_path.clone();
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
            .get_or_insert_with(|| host.latest::<Result<String, DecryptError>>())
            .request(move || {
                let result = decrypt(&armor, &path, passphrase.as_deref());
                if let Some(mut owned) = passphrase {
                    owned.zeroize();
                }
                result
            });
    }
}

enum Stage {
    Compose(Compose),
    Encrypt(Box<Encrypt>),
    Decrypt(Box<Decrypt>),
}

/// One shared view whose stage carries its own data and background job.
/// Titles, subtitles and HUDs never contain the message, armor or passphrase;
/// decrypted plaintext appears only in the decrypt result detail.
struct MessageView {
    stage: Stage,
    ops: Ops,
    sections: Vec<Section>,
}

impl MessageView {
    fn compose(
        ops: Ops,
        clipboard: Option<Receiver<Option<String>>>,
        history: Option<Latest<Option<String>>>,
    ) -> Self {
        let mut view = Self {
            stage: Stage::Compose(Compose {
                text: String::new(),
                edited: false,
                clipboard,
                history,
                query: None,
                error: None,
            }),
            ops,
            sections: Vec::new(),
        };
        view.rebuild();
        view
    }

    fn encrypt(plaintext: String, ops: Ops) -> Self {
        let mut view = Self {
            stage: Stage::Encrypt(Box::new(Encrypt {
                plaintext,
                username: String::new(),
                username_error: None,
                phase: EncryptPhase::Username,
                job: None,
            })),
            ops,
            sections: Vec::new(),
        };
        view.rebuild();
        view
    }

    fn decrypt(armor: String, ops: Ops) -> Self {
        let mut view = Self {
            stage: Stage::Decrypt(Box::new(Decrypt {
                armor,
                key_path: DEFAULT_KEY_PATH.to_string(),
                path_error: None,
                passphrase: String::new(),
                passphrase_error: None,
                passphrase_needed: false,
                phase: DecryptPhase::Path,
                job: None,
            })),
            ops,
            sections: Vec::new(),
        };
        view.rebuild();
        view
    }

    fn rebuild(&mut self) {
        self.sections.clear();
        let items: Vec<Item> = match &self.stage {
            Stage::Compose(c) => {
                if let Some(error) = &c.error {
                    vec![
                        sym_item(
                            "error",
                            "Couldn't load that text",
                            Action::new("Back", Effect::Pop),
                            "warning",
                            "Message",
                        )
                        .subtitle(error.clone()),
                    ]
                } else if c.text.is_empty() {
                    vec![sym_item(
                        "hint",
                        "Type or paste a message",
                        Action::new("Edit Input", Effect::EditInput),
                        "terminal",
                        "Message",
                    )]
                } else if let Some(message) = too_large(&c.text) {
                    vec![sym_item(
                        "hint",
                        message,
                        Action::new("Edit Input", Effect::EditInput),
                        "warning",
                        "Message",
                    )]
                } else if is_armored(&c.text) {
                    vec![
                        sym_item(
                            "offer",
                            "Decrypt Message",
                            Action::new("Decrypt Message", payload("decrypt")),
                            "key",
                            "Encrypted message",
                        )
                        .subtitle("Age armor detected"),
                    ]
                } else {
                    vec![
                        sym_item(
                            "offer",
                            "Encrypt Message",
                            Action::new("Encrypt Message", payload("encrypt")),
                            "key",
                            "Message",
                        )
                        .subtitle("For a GitHub user"),
                    ]
                }
            }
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
                DecryptPhase::Error(message) => vec![error_item(
                    "error",
                    "Decryption failed",
                    message,
                    Action::new("Try Again", payload("retry")),
                    Action::new("Close", Effect::Close),
                )],
            },
        };
        if !items.is_empty() {
            self.sections.push(Section { title: None, items });
        }
    }

    fn poll_compose(c: &mut Compose) -> (bool, Option<String>) {
        let mut changed = false;
        if let Some(rx) = &c.clipboard {
            match rx.try_recv() {
                Ok(text) => {
                    c.clipboard = None;
                    if !c.edited
                        && let Some(text) = text
                    {
                        if let Some(message) = is_armored(&text).then(|| too_large(&text)).flatten()
                        {
                            c.error = Some(message.to_string());
                            changed = true;
                        } else if is_armored(&text) {
                            c.query = Some(text);
                            changed = true;
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => c.clipboard = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(history) = &c.history
            && let Some(loaded) = history.take()
        {
            c.history = None;
            if c.edited {
                return (changed, None);
            }
            match loaded {
                None => {
                    c.error =
                        Some("Couldn't load that clipboard entry. Go back and try again.".into());
                    changed = true;
                }
                Some(text) => match too_large(&text) {
                    Some(message) => {
                        c.error = Some(message.to_string());
                        changed = true;
                    }
                    // Enter the requested step directly with the exact bytes;
                    // take_query lets the shell normalize CRLF away.
                    None => return (true, Some(text)),
                },
            }
        }
        (changed, None)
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
            Stage::Compose(_) => "Message",
            Stage::Encrypt(_) => "Encrypt Message",
            Stage::Decrypt(_) => "Decrypt Message",
        }
    }

    fn placeholder(&self) -> &str {
        match &self.stage {
            Stage::Compose(_) => "Type or paste a message…",
            Stage::Encrypt(_) | Stage::Decrypt(_) => "",
        }
    }

    fn initial_query(&self) -> String {
        match &self.stage {
            Stage::Compose(c) => c.text.clone(),
            _ => String::new(),
        }
    }

    fn multiline_query(&self) -> bool {
        matches!(self.stage, Stage::Compose(_))
    }

    fn take_query(&mut self) -> Option<String> {
        match &mut self.stage {
            Stage::Compose(c) => c.query.take(),
            _ => None,
        }
    }

    fn set_query(&mut self, query: &str) {
        if let Stage::Compose(c) = &mut self.stage {
            if !query.is_empty() {
                c.clipboard = None;
                c.query = None;
                c.error = None;
                if let Some(history) = &c.history {
                    history.cancel();
                }
                c.edited = true;
            }
            c.text = query.to_string();
            self.rebuild();
        }
    }

    fn set_field(&mut self, id: &str, value: String) {
        match &mut self.stage {
            Stage::Encrypt(e) if id == "username" => {
                e.username = value;
                e.username_error = None;
            }
            Stage::Decrypt(d) => match id {
                "key_path" => {
                    d.key_path = value;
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
            Stage::Encrypt(e) => {
                if !matches!(e.phase, EncryptPhase::Username) {
                    return Outcome::Done(Vec::new());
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
                if d.key_path.trim().is_empty() {
                    d.path_error = Some("Enter the path to your SSH private key".to_string());
                } else if d.passphrase_needed && d.passphrase.is_empty() {
                    d.passphrase_error = Some("Enter the passphrase for this key".to_string());
                } else {
                    d.start(host, self.ops);
                }
            }
            Stage::Compose(_) => {}
        }
        self.rebuild();
        Outcome::Done(Vec::new())
    }

    fn screen(&self) -> Screen<'_> {
        match &self.stage {
            Stage::Compose(_) => Screen::List {
                sections: &self.sections,
            },
            Stage::Encrypt(e) => {
                if matches!(e.phase, EncryptPhase::Username) {
                    let mut field = Field::text("username", "GitHub username")
                        .value(e.username.clone())
                        .placeholder("octocat");
                    field.error = e.username_error.clone();
                    Screen::Form(Form {
                        fields: vec![field],
                        submit_title: "Look Up Keys".to_string(),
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
                        .value(d.key_path.clone())
                        .placeholder(DEFAULT_KEY_PATH);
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
            (Stage::Compose(c), _) => {
                let markdown = if let Some(message) = too_large(&c.text)
                    .map(str::to_string)
                    .or_else(|| c.error.clone())
                {
                    return Some(Detail {
                        markdown: message,
                        image: None,
                        metadata: Vec::new(),
                    });
                } else if c.text.is_empty() {
                    "Type or paste the message to encrypt, or paste age armor to decrypt it."
                } else if is_armored(&c.text) {
                    "This looks like age armor. It is decrypted locally with your SSH key, and the plaintext is shown only in the result."
                } else {
                    "Encrypt this message for a GitHub user's SSH keys. You will confirm the exact recipient before anything is copied."
                };
                Some(Detail {
                    markdown: markdown.to_string(),
                    image: None,
                    metadata: Vec::new(),
                })
            }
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
            (Stage::Decrypt(d), "error") => {
                let DecryptPhase::Error(message) = &d.phase else {
                    return None;
                };
                Some(Detail {
                    markdown: format!("{message}. Try again, or check the key path."),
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
            Stage::Compose(c) => {
                let (ch, loaded) = Self::poll_compose(c);
                changed = ch;
                if let Some(text) = loaded {
                    let ops = self.ops;
                    self.stage = if is_armored(&text) {
                        Self::decrypt(text, ops).stage
                    } else {
                        Self::encrypt(text, ops).stage
                    };
                }
            }
            Stage::Encrypt(e) => {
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
                    && let Some(result) = job.take()
                {
                    match result {
                        Ok(plaintext) => {
                            d.armor.clear();
                            d.phase = DecryptPhase::Result { plaintext };
                        }
                        Err(DecryptError::PassphraseRequired) => {
                            d.phase = DecryptPhase::Path;
                            d.passphrase_needed = true;
                            wipe(&mut d.passphrase);
                            d.passphrase_error = Some(
                                "This key needs a passphrase. Enter it to decrypt.".to_string(),
                            );
                        }
                        Err(DecryptError::Failed(message)) => {
                            wipe(&mut d.passphrase);
                            d.phase = DecryptPhase::Error(message.to_string());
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
            Stage::Compose(c) => match p.0.as_ref() {
                "encrypt"
                    if !c.text.is_empty()
                        && too_large(&c.text).is_none()
                        && !is_armored(&c.text) =>
                {
                    return Outcome::Push(Box::new(Self::encrypt(c.text.clone(), self.ops)));
                }
                "decrypt"
                    if !c.text.is_empty()
                        && too_large(&c.text).is_none()
                        && is_armored(&c.text) =>
                {
                    return Outcome::Push(Box::new(Self::decrypt(c.text.clone(), self.ops)));
                }
                _ => return hud_done("Enter a message first"),
            },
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
                "retry" => {
                    if matches!(d.phase, DecryptPhase::Error(_)) {
                        wipe(&mut d.passphrase);
                        d.phase = DecryptPhase::Path;
                    }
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
