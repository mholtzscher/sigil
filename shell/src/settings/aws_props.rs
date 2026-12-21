//! AWS settings edits through persistence and live plugin replacement.
use super::*;
use sigil_core::PluginId;
use std::fs;
use tear_pbt::prelude::*;

struct Shortcuts;
impl desktop::Registrar for Shortcuts {
    fn bind(
        &self,
        _: Option<sigil_core::CommandRef>,
        _: rune::Shortcut,
    ) -> Result<rune::ShortcutId, String> {
        Ok(rune::ShortcutId(1))
    }
    fn unbind(&self, _: rune::ShortcutId) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Edit {
    Enabled(bool),
    Text(&'static str, &'static str, Option<&'static str>),
    Invalid(&'static str, &'static str),
}

#[tear_pbt::test]
fn edits_persist_and_replace_aws() {
    use Edit::*;
    let initial = gens::constant_from([
        ("", true, None),
        ("[plugins.aws]\nregion='eu-west-1'", true, Some("eu-west-1")),
        (
            "[plugins.aws]\nenabled=false\nregion='eu-west-1'",
            false,
            Some("eu-west-1"),
        ),
        ("[plugins.aws]\nenabled=1", false, None),
    ]);
    let mut edits = vec![
        Enabled(true),
        Enabled(false),
        Text(
            "start_url",
            "https://acme.awsapps.com/start",
            Some("https://acme.awsapps.com/start"),
        ),
        Text(
            "start_url",
            "  https://example.awsapps.com/start/  ",
            Some("https://example.awsapps.com/start"),
        ),
        Text(
            "start_url",
            "https://org.portal.eu-west-1.app.aws",
            Some("https://org.portal.eu-west-1.app.aws"),
        ),
        Text("start_url", "", None),
        Invalid("start_url", "http://acme.awsapps.com/start"),
        Invalid("start_url", "https://acme.awsapps.com/start?q=1"),
        Invalid("start_url", "https://acme.awsapps.com/start#fragment"),
    ];
    for key in ["region", "default_console_region"] {
        edits.extend([
            Text(key, " us-east-1 ", Some("us-east-1")),
            Text(key, "us-gov-west-1", Some("us-gov-west-1")),
            Text(key, "cn-north-1", Some("cn-north-1")),
            Text(key, "", None),
            Invalid(key, "bad region"),
            Invalid(key, "US-EAST-1"),
            Invalid(key, "../evil"),
        ]);
    }
    let steps = gens::vec(gens::constant_from(edits), 1..=10);
    property(
        (initial, steps),
        |_, ((initial, mut enabled, region), steps)| {
            let (_dir, store) =
                tests::temporary(&format!("[plugins.clipboard]\nmax_entries=42\n{initial}"));
            let path = store.path.as_ref().unwrap();
            let schema = store::schema("aws");
            let (mut config, _) = store.read().unwrap();
            assert_eq!(
                config.section_errors.contains_key("aws"),
                initial.contains("enabled=1")
            );
            let mut expected = sigil_aws::Settings {
                region: region.map(String::from),
                ..Default::default()
            };
            let plugin = store::plugin(&mut config, "aws", None);
            let mut panel = Shell::new(None, vec![plugin], vec![]);
            panel.registry.start();
            let mut active = desktop::Active::new();
            let host = Shortcuts;
            for step in steps {
                let (key, value) = match step {
                    Enabled(on) => ("enabled", V::Bool(on)),
                    Text(key, raw, _) | Invalid(key, raw) => (key, V::String(raw.into())),
                };
                let before = fs::read(path).unwrap();
                let version = panel.registry.catalog_version();
                let manifests = panel.registry.manifests();
                let result = store.save("aws", &schema, key, &Change::Field(value), &manifests);
                match step {
                    Invalid(..) => {
                        assert!(matches!(result, Err(SaveError::Edit(_))));
                        assert_eq!(fs::read(path).unwrap(), before);
                        assert_eq!(panel.registry.catalog_version(), version);
                        assert_eq!(
                            format!("{:?}", panel.registry.manifests()),
                            format!("{manifests:?}")
                        );
                        continue;
                    }
                    Enabled(on) => enabled = on,
                    Text(key, _, normalized) => {
                        let value = normalized.map(String::from);
                        match key {
                            "start_url" => expected.start_url = value,
                            "region" => expected.region = value,
                            "default_console_region" => expected.default_console_region = value,
                            _ => unreachable!(),
                        }
                    }
                }
                let mut installed = result
                    .unwrap()
                    .install(&panel.registry, &mut active, &host)
                    .unwrap();
                panel.apply_settings(&mut installed);
                let text = fs::read_to_string(path).unwrap();
                for config in [Config::parse(&text), store.read().unwrap().0] {
                    assert!(config.section_errors.is_empty());
                    assert_eq!(config.clipboard.max_entries, Some(42));
                    assert_eq!(config.enabled("aws"), enabled);
                    assert_eq!(config.aws.as_ref(), Some(&expected));
                }
                assert!(panel.registry.catalog_version() > version);
                let manifest = &panel.registry.manifests()[0];
                assert_eq!(manifest.id, PluginId("aws"));
                let commands: Vec<_> = manifest.commands.iter().map(|c| c.id.0).collect();
                if enabled {
                    assert_eq!(commands, ["environments", "sync"]);
                } else {
                    assert!(commands.is_empty());
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn aws_settings_layout_across_window_sizes() {
    let width = gens::constant_from([760., 850.]);
    let height = gens::constant_from([510., 619., 620., 680.]);
    let url = gens::constant_from([
        "https://ssoins-1234567890abcdef.portal.us-east-1.app.aws",
        "https://start.us-gov-west-1.us-gov-home.awsapps.com/directory/acme",
    ]);
    let region = gens::constant_from(["us-gov-west-1", "ap-southeast-7", "eu-central-2"]);
    property(
        (width, height, url, region),
        |_, (width, height, url, region)| {
            let mut rt = app().headless_runtime((width, height), rune::Env::new(true, 1.));
            let aws = rt.state.pages.iter().position(|p| p.id == "aws").unwrap();
            let page = &mut rt.state.pages[aws];
            let inputs = [
                ("start_url", url),
                ("region", region),
                ("default_console_region", region),
            ]
            .map(|(key, value)| {
                let i = page
                    .schema
                    .fields
                    .iter()
                    .position(|f| f.key == key)
                    .unwrap();
                assert!(matches!(page.schema.fields[i].kind, K::Validated { .. }));
                page.rows[i].edit.replace_text(value.to_string());
                format!("edit-{aws}-{i}")
            });
            rt.frame(0.02);
            let elements = rt.elements();
            let rect = |key: &str| {
                elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key}"))
                    .rect
            };
            let [left, _, nav_width, _] = rect("settings-nav");
            assert!(nav_width <= 204.);
            let compact = height < 620.;
            assert_eq!(
                elements
                    .iter()
                    .any(|e| !e.exiting && e.text.as_deref() == Some("Settings")),
                !compact
            );
            assert_eq!(rt.state.pages.len(), 3 + PLUGINS.len());
            assert!(rt.state.pages.iter().any(|page| page.id == "calendar"));
            for page in &rt.state.pages {
                let [x, y, w, h] = rect(&format!("page-{}", page.id));
                assert!(
                    x >= left && w > 0. && x + w <= left + nav_width,
                    "{}",
                    page.id
                );
                assert_eq!(h, if compact { 30. } else { 36. });
                assert!(
                    y >= 0. && y + h <= height,
                    "{}: {y}+{h} > {height}",
                    page.id
                );
            }
            rt.click("page-aws");
            rt.frame(0.02);
            assert_eq!(rt.state.page, aws);
            let elements = rt.elements();
            for key in inputs {
                let input = elements
                    .iter()
                    .find(|e| !e.exiting && e.role == "textbox" && e.key.as_deref() == Some(&key))
                    .unwrap();
                let [x, _, w, h] = input.rect;
                assert!(
                    x >= left + nav_width && w > 300. && x + w <= width && h > 0.,
                    "{key}: {:?}",
                    input.rect
                );
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
