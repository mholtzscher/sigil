use super::{DecryptPhase, EncryptPhase, InputMode, MessageView, Ops, Stage};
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
    let draft = |mode, text: &str| {
        MessageView::draft(
            mode,
            text.to_string(),
            None,
            FIXTURE_OPS,
            Arc::new(String::new()),
        )
    };
    match scene {
        "message-identity" => Box::new(draft(InputMode::History, "Fixture message")),
        "message-keys" => {
            let mut view = draft(InputMode::History, "Fixture message");
            if let Stage::Encrypt(e) = &mut view.stage {
                e.username = "fixture-user".to_string();
                e.phase = EncryptPhase::Keys {
                    recipient: Recipient {
                        login: "fixture-user".to_string(),
                        fingerprints: vec![
                            "SHA256:fixture00000000000000000000000000000000000".to_string(),
                            "SHA256:fixture11111111111111111111111111111111111".to_string(),
                        ],
                        keys: Vec::new(),
                    },
                };
            }
            view.rebuild();
            Box::new(view)
        }
        "message-passphrase" => {
            let mut view = MessageView::decrypt(
                FIXTURE_ARMOR.to_string(),
                FIXTURE_OPS,
                Arc::new(String::new()),
            );
            if let Stage::Decrypt(d) = &mut view.stage {
                d.passphrase_needed = true;
            }
            Box::new(view)
        }
        "message-result" | "message-masked" => {
            let mut view = MessageView::decrypt(
                FIXTURE_ARMOR.to_string(),
                FIXTURE_OPS,
                Arc::new(String::new()),
            );
            if let Stage::Decrypt(d) = &mut view.stage {
                d.armor.clear();
                d.phase = DecryptPhase::Result {
                    plaintext: "Fixture plaintext".to_string(),
                };
            }
            view.rebuild();
            Box::new(view)
        }
        "message-path" => {
            let mut view = MessageView::decrypt(
                FIXTURE_ARMOR.to_string(),
                FIXTURE_OPS,
                Arc::new(String::new()),
            );
            if let Stage::Decrypt(d) = &mut view.stage {
                d.path_error =
                    Some("SSH key file not found; check the path and try again.".to_string());
            }
            Box::new(view)
        }
        "message-cancelled" => {
            let mut view = MessageView::decrypt(
                FIXTURE_ARMOR.to_string(),
                FIXTURE_OPS,
                Arc::new(String::new()),
            );
            if let Stage::Decrypt(d) = &mut view.stage {
                d.key_path = None;
            }
            Box::new(view)
        }
        "message-paste" => Box::new(draft(InputMode::DecryptOnly, "")),
        "message-compose" | "message-compose-masked" => {
            let mut view = draft(InputMode::Combined, "Fixture message\nSecond line");
            if let Stage::Encrypt(e) = &mut view.stage {
                e.username = "fixture-user".to_string();
            }
            view.rebuild();
            Box::new(view)
        }
        other => panic!("unknown message fixture scene: {other}"),
    }
}
