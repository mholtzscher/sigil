use super::*;
use sigil_core::{PluginId, Query, Registry, Services, settings::validate};
use std::{path::PathBuf, sync::Arc};
use tear_pbt::prelude::*;

pub(crate) struct Inline;

impl Services for Inline {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) {
        job()
    }
    fn wake(&self) {}
    fn data_dir(&self) -> PathBuf {
        unreachable!()
    }
    fn cache_dir(&self) -> PathBuf {
        unreachable!()
    }
}

#[tear_pbt::test]
fn tool_visibility() {
    property(gens::u8_range(0..=255), |_, disabled| {
        let groups: [(&str, &[&str]); 8] = [
            ("uuid", &["v4", "v7"]),
            ("jwt", &["jwt"]),
            ("timestamp", &["timestamp"]),
            ("url", &["url"]),
            ("json", &["json"]),
            ("base64", &["base64"]),
            ("case", &["case"]),
            ("message", &["message"]),
        ];
        let schema = settings_schema();
        assert_eq!(schema.fields.len(), groups.len() + 1 + usize::from(cfg!(target_os = "macos")));
        let mut raw = serde_json::json!({});
        for (i, (key, _)) in groups.iter().enumerate() {
            let field = &schema.fields[i];
            assert_eq!(&field.key, key);
            assert_eq!(field.kind, FieldKind::Toggle);
            assert_eq!(field.default, SettingValue::Bool(true));
            if disabled & (1 << i) != 0 {
                raw[*key] = false.into();
            }
        }
        let ssh = &schema.fields[groups.len()];
        assert_eq!(ssh.key, "ssh_key_path");
        assert_eq!(ssh.kind, FieldKind::File);
        assert_eq!(
            ssh.default,
            SettingValue::String("~/.ssh/id_ed25519".into())
        );
        #[cfg(target_os = "macos")]
        {
            let secret = &schema.fields[groups.len() + 1];
            assert_eq!(secret.key, "ssh_passphrase");
            assert!(matches!(&secret.kind, FieldKind::Secret { account } if account == "devtools.ssh_passphrase"));
        }
        let config: Config = serde_json::from_value(raw.clone()).unwrap();
        let saved = serde_json::to_value(&config).unwrap();
        assert_eq!(
            serde_json::from_value::<Config>(saved.clone()).unwrap(),
            config
        );
        assert_eq!(saved["ssh_key_path"], "~/.ssh/id_ed25519");
        let plugin = Arc::new(DevTools::new(config));
        let registry = Registry::new(vec![plugin.clone()], Arc::new(Inline)).unwrap();
        registry.start();
        let host = registry.host(PluginId("devtools"));
        let hits = registry.search_job(Query::new("dev"), Default::default(), 20)();
        let mut expected = vec![];
        for (key, ids) in groups {
            let enabled = raw.get(key).is_none();
            assert_eq!(saved[key], enabled);
            for &id in ids {
                if key != "uuid" {
                    assert_eq!(
                        plugin.open(&CommandId(id), host.clone()).is_some(),
                        enabled,
                        "{id}"
                    );
                    if enabled {
                        expected.push(format!("command/{id}"));
                    }
                } else if enabled {
                    expected.push(id.to_owned());
                }
            }
        }
        let mut actual: Vec<_> = hits
            .iter()
            .map(|hit| hit.item.key.as_str().to_owned())
            .collect();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
        for command in plugin.manifest().commands {
            if command.id.0 == "message" {
                assert_eq!(command.title, "Encrypt or Decrypt Text");
            }
            let aliases = match command.id.0 {
                "jwt" => "decode,token,claims",
                "timestamp" => "unix,epoch,date,time",
                "url" => "parse,uri,query,link",
                "json" => concat!(
                    "format,pretty,beautify,indent,minify,unformat,compact,compress,",
                    "validate,check,lint,stringify,escape,quote,unstringify,unescape,unquote,",
                    "Format JSON,Minify JSON,Validate JSON,Stringify JSON,Unstringify JSON"
                ),
                "base64" => "b64,encode,decode,Encode Base64,Decode Base64",
                "case" => "camel,snake,kebab,pascal,uppercase,lowercase",
                "message" => "encrypt,decrypt,secret,age,github",
                id => panic!("unexpected command {id}"),
            };
            for alias in aliases.split(',').chain(["dev"]) {
                assert!(
                    command.keywords.contains(&alias),
                    "{} missing {alias}",
                    command.id.0
                );
                let matches = registry.search_job(Query::new(alias), Default::default(), 20)();
                let key = format!("command/{}", command.id.0);
                assert!(
                    matches.iter().any(|hit| hit.item.key.as_str() == key),
                    "{alias}"
                );
            }
        }
        if !plugin.config.uuid {
            let Outcome::Done(effects) = plugin.perform(Payload("paste:v4".into()), &host) else {
                panic!()
            };
            assert!(matches!(effects.as_slice(), [Effect::Hud(_)]));
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn ssh_key_path() {
    let parts = gens::vec(
        gens::constant_from(["a", "id_ed25519", ".ssh", "my key"]),
        1..=2,
    );
    let cases = gens::tuple((parts, gens::usize_range(0..=11)));
    property(cases, |cx, (parts, format)| {
        let path = parts.join("/");
        let (candidate, valid) = match format {
            0 => (format!("/{path}"), true),
            1 => (format!("~/{path}"), true),
            2 => (String::new(), true), // clear: omitted below resets to the default
            3 => (path.clone(), false),
            4 => (format!("~{path}"), false),
            5 => ("~/".to_string(), false),
            6 => ("/".to_string(), false),
            7 => (format!(" /{path}"), false),
            8 => (format!("/{path}\n{path}"), false),
            9 => (format!("/{path}/PRIVATE KEY backup"), true),
            10 => ("-----BEGIN OPENSSH PRIVATE KEY-----".to_string(), false),
            _ => (
                format!("/-----BEGIN OPENSSH PRIVATE KEY-----\n{path}"),
                false,
            ),
        };
        cx.collect(if valid { "accepted" } else { "rejected" });
        let schema = settings_schema();
        let r = validate(
            &schema,
            "ssh_key_path",
            &SettingValue::String(candidate.clone()),
        );
        assert_eq!(r.is_ok(), valid, "format {format}");
        if let Err(e) = &r {
            assert!(!e.contains("PRIVATE KEY") && !e.contains("BEGIN"), "{e}");
        }
        if valid {
            let mut raw = serde_json::json!({});
            if format != 2 {
                raw["ssh_key_path"] = candidate.clone().into();
            }
            let config: Config = serde_json::from_value(raw).unwrap();
            let expected = if format == 2 {
                "~/.ssh/id_ed25519".into()
            } else {
                candidate
            };
            assert_eq!(config.ssh_key_path, expected);
            let saved = serde_json::to_value(&config).unwrap();
            assert_eq!(
                serde_json::from_value::<Config>(saved.clone()).unwrap(),
                config
            );
            assert!(saved.get("ssh_passphrase").is_none(), "{saved}");
        }
    })
    .example((vec!["id_ed25519"], 1))
    .example((vec!["id_ed25519"], 9))
    .example((vec!["id_ed25519"], 10))
    .cover("accepted", 1.)
    .cover("rejected", 1.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
