use super::*;
use sigil_core::{Query, Registry};
use std::collections::BTreeSet;
use tear_pbt::prelude::*;

const ID: &str = "devtools";
const GROUPS: [(&str, &[&str]); 7] = [
    ("uuid", &[]),
    ("jwt", &["jwt"]),
    ("timestamp", &["timestamp"]),
    ("url", &["url"]),
    (
        "json",
        &[
            "format-json",
            "minify-json",
            "validate-json",
            "stringify-json",
            "unstringify-json",
        ],
    ),
    ("base64", &["encode-base64", "decode-base64"]),
    ("case", &["case"]),
];

#[tear_pbt::test]
fn saved_switches_control_replacements() {
    let edits = gens::vec(
        gens::tuple((
            gens::constant_from([
                "enabled",
                "enabled",
                "uuid",
                "jwt",
                "timestamp",
                "url",
                "json",
                "base64",
                "case",
            ]),
            gens::constant_from([false, true]),
        )),
        1..=8,
    );
    property(edits, |_, steps| {
        let (_dir, store) = tests::temporary("[hotkeys]\n'devtools.jwt' = 'alt+j'\n");
        let schema = store::schema(ID);
        let mut disabled = BTreeSet::new();
        let registry = Registry::new(
            vec![store::plugin(&mut Config::default(), ID, None)],
            Arc::new(crate::services::Workers::default()),
        )
        .unwrap();
        registry.start();
        for (key, value) in steps {
            if value {
                disabled.remove(key);
            } else {
                disabled.insert(key);
            }
            let saved = store
                .save(
                    ID,
                    &schema,
                    key,
                    &Change::Field(V::Bool(value)),
                    &registry.manifests(),
                )
                .unwrap();
            registry.replace(saved.replacement.unwrap()).unwrap();
            let (fresh, _) = store.read().unwrap();
            let master = !disabled.contains("enabled");
            assert_eq!(fresh.enabled(ID), master);
            let settings = serde_json::to_value(fresh.devtools.as_ref().unwrap()).unwrap();
            let mut expected = BTreeSet::new();
            for (group, commands) in GROUPS {
                let on = !disabled.contains(group);
                assert_eq!(settings[group], on);
                if master && on {
                    expected.extend(commands.iter().copied());
                }
            }
            let manifests = registry.manifests();
            let actual = manifests[0]
                .commands
                .iter()
                .map(|cmd| cmd.id.0)
                .collect::<BTreeSet<_>>();
            assert_eq!(actual, expected);
            assert!(store::check_shortcut(&fresh, &manifests, "hotkey", "alt+j").is_err());
            let hits = registry.search_job(Query::new("dev"), Default::default(), 20)();
            let uuids = hits
                .iter()
                .filter(|h| h.data.title.starts_with("Generate UUID"))
                .count();
            assert_eq!(
                uuids,
                if master && !disabled.contains("uuid") {
                    2
                } else {
                    0
                }
            );
            assert_eq!(hits.len(), expected.len() + uuids);
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
