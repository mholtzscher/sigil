use super::{DecryptPhase, EncryptPhase, MessageView, Ops, Stage};
use crate::crypto::{DecryptError, Recipient};
use sigil_core::View;

fn fixture_lookup(_login: &str) -> Result<Recipient, &'static str> {
    Err("fixture data only")
}

fn fixture_encrypt(_recipient: &Recipient, _plaintext: &str) -> Result<String, &'static str> {
    Err("fixture data only")
}

fn fixture_decrypt(_armor: &str, _path: &str, _pass: Option<&str>) -> Result<String, DecryptError> {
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
    match scene {
        "message-identity" => Box::new(MessageView::encrypt(
            "Fixture message".to_string(),
            FIXTURE_OPS,
        )),
        "message-keys" => {
            let mut view = MessageView::encrypt("Fixture message".to_string(), FIXTURE_OPS);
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
            let mut view = MessageView::decrypt(FIXTURE_ARMOR.to_string(), FIXTURE_OPS);
            if let Stage::Decrypt(d) = &mut view.stage {
                d.passphrase_needed = true;
            }
            Box::new(view)
        }
        "message-result" | "message-masked" => {
            let mut view = MessageView::decrypt(FIXTURE_ARMOR.to_string(), FIXTURE_OPS);
            if let Stage::Decrypt(d) = &mut view.stage {
                d.armor.clear();
                d.phase = DecryptPhase::Result {
                    plaintext: "Fixture plaintext".to_string(),
                };
            }
            view.rebuild();
            Box::new(view)
        }
        "message-path" => Box::new(MessageView::decrypt(FIXTURE_ARMOR.to_string(), FIXTURE_OPS)),
        _ => {
            let mut view = MessageView::compose(FIXTURE_OPS, None, None);
            if let Stage::Compose(c) = &mut view.stage {
                c.text = "Fixture message\nSecond line".to_string();
                c.edited = true;
            }
            view.rebuild();
            Box::new(view)
        }
    }
}
