use super::*;
use launcher_core::{PluginId, Query, Registry, Run, Services};
use std::{path::PathBuf, sync::Arc};

struct Inline;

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

fn registry() -> Registry {
    let registry = Registry::new(vec![Arc::new(Uuids::new())], Arc::new(Inline)).unwrap();
    registry.start();
    registry
}

#[test]
fn publishes_searchable_generators() {
    let registry = registry();
    let find = |q| registry.search_job(Query::new(q), Default::default(), 10)();
    for query in ["uuid", "guid"] {
        let hits = find(query);
        assert_eq!(hits.len(), 2);
        for (hit, version, subtitle) in
            [(&hits[0], "v4", "Random"), (&hits[1], "v7", "Time-ordered")]
        {
            assert_eq!(hit.item.plugin, PluginId("uuid"));
            assert_eq!(hit.data.title, format!("Generate UUID {version}"));
            assert_eq!(hit.data.subtitle.as_deref(), Some(subtitle));
            assert!(matches!(hit.data.icon, Icon::Symbol("uuid")));
            let actions: Vec<_> = hit.data.actions.iter().collect();
            assert_eq!(actions.len(), 2);
            assert_eq!(actions[0].title, "Paste UUID");
            assert_eq!(actions[1].title, "Copy UUID");
            assert_eq!(actions[1].shortcut, Some(Shortcut("cmd+enter")));
            for (action, verb) in actions.iter().zip(["paste", "copy"]) {
                assert!(
                    matches!(&action.run, Run::Plugin(p) if p.0.as_ref() == format!("{verb}:{version}"))
                );
            }
        }
    }
    for (query, version) in [
        ("random", "v4"),
        ("v7", "v7"),
        ("time", "v7"),
        ("sortable", "v7"),
    ] {
        let hits = find(query);
        assert_eq!(hits.len(), 1, "query: {query}");
        assert_eq!(
            hits[0].data.title,
            format!("Generate UUID {version}"),
            "query: {query}"
        );
    }
}

fn perform(host: &Host, payload: &str) -> Effect {
    let Outcome::Done(effects) = Uuids::new().perform(Payload(payload.into()), host) else {
        panic!("unexpected view");
    };
    let [effect] = effects.try_into().expect("expected one effect");
    effect
}

#[test]
fn generates_fresh_canonical_uuids_on_each_action() {
    let host = registry().host(PluginId("uuid"));
    for version in [4, 7] {
        for verb in ["paste", "copy"] {
            let generate = || {
                let clip = match (verb, perform(&host, &format!("{verb}:v{version}"))) {
                    ("paste", Effect::Paste(clip)) | ("copy", Effect::Copy(clip)) => clip,
                    _ => panic!("unexpected effect"),
                };
                let text = clip.text.unwrap();
                let uuid = Uuid::parse_str(&text).unwrap();
                assert_eq!(uuid.get_version_num(), version);
                assert_eq!(uuid.hyphenated().to_string(), text);
                text
            };
            let first = generate();
            let second = generate();
            assert_ne!(first, second);
            if version == 7 {
                assert!(first < second);
            }
        }
    }
}

#[test]
fn unknown_payload_returns_only_a_hud() {
    let host = registry().host(PluginId("uuid"));
    assert!(matches!(perform(&host, "copy:v5"), Effect::Hud(_)));
}
