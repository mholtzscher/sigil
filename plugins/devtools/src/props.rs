use super::*;
use sigil_core::{PluginId, Query, Registry, Services};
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
        assert_eq!(schema.fields.len(), groups.len());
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
        let config: Config = serde_json::from_value(raw.clone()).unwrap();
        let saved = serde_json::to_value(&config).unwrap();
        assert_eq!(
            serde_json::from_value::<Config>(saved.clone()).unwrap(),
            config
        );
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
