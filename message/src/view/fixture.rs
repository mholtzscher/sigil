use super::{
    DEFAULT_KEY_PATH, Decrypt, DecryptPhase, Encrypt, EncryptPhase, InputMode, MessageView, Ops,
    Stage,
};
use crate::KeySource;
use crate::crypto::{DecryptError, Recipient};
use sigil_core::View;
use std::sync::Arc;

fn fixture_lookup(_login: &str) -> Result<Recipient, &'static str> {
    Err("fixture data only")
}

fn fixture_encrypt(_recipient: &Recipient, _plaintext: &str) -> Result<String, &'static str> {
    Err("fixture data only")
}

fn fixture_decrypt(
    _armor: &str,
    _path: &str,
    _pass: Option<&str>,
    _keys: &dyn KeySource,
) -> Result<String, DecryptError> {
    Err(DecryptError::Failed("fixture data only"))
}

const FIXTURE_OPS: Ops = Ops {
    lookup: fixture_lookup,
    encrypt: fixture_encrypt,
    decrypt: fixture_decrypt,
};

const FIXTURE_ARMOR: &str =
    "-----BEGIN AGE ENCRYPTED FILE-----\nZm9v\n-----END AGE ENCRYPTED FILE-----";

pub fn fixture(scene: &str) -> Box<dyn View> {
    let draft = |mode, text: &str| Encrypt::new(mode, text.to_string());
    let decrypt = || Decrypt::new(FIXTURE_ARMOR.into(), Some(DEFAULT_KEY_PATH.into()));
    let stage = match scene {
        "message-identity" => {
            Stage::Encrypt(Box::new(draft(InputMode::History, "Fixture message")))
        }
        "message-keys" => {
            let mut e = draft(InputMode::History, "Fixture message");
            e.username = "fixture-user".into();
            e.phase = EncryptPhase::Keys {
                recipient: Recipient {
                    login: e.username.clone(),
                    fingerprints: vec![
                        "SHA256:fixture00000000000000000000000000000000000".into(),
                        "SHA256:fixture11111111111111111111111111111111111".into(),
                    ],
                    keys: Vec::new(),
                },
            };
            Stage::Encrypt(Box::new(e))
        }
        "message-passphrase" => {
            let mut d = decrypt();
            d.passphrase_needed = true;
            Stage::Decrypt(Box::new(d))
        }
        "message-result" | "message-masked" => {
            let mut d = decrypt();
            d.armor.clear();
            d.phase = DecryptPhase::Result {
                plaintext: "Fixture plaintext".into(),
            };
            Stage::Decrypt(Box::new(d))
        }
        "message-path" => {
            let mut d = decrypt();
            d.path_error = Some("SSH key file not found; check the path and try again.".into());
            Stage::Decrypt(Box::new(d))
        }
        "message-cancelled" => Stage::Decrypt(Box::new(Decrypt::new(FIXTURE_ARMOR.into(), None))),
        "message-paste" => Stage::Encrypt(Box::new(draft(InputMode::DecryptOnly, ""))),
        "message-compose" | "message-compose-masked" => {
            let mut e = draft(InputMode::Combined, "Fixture message\nSecond line");
            e.username = "fixture-user".into();
            Stage::Encrypt(Box::new(e))
        }
        other => panic!("unknown message fixture scene: {other}"),
    };
    Box::new(MessageView::new(
        stage,
        FIXTURE_OPS,
        Arc::new(String::new()),
    ))
}
