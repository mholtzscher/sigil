use crate::{Settings, settings_schema};
use sigil_core::settings::{SettingValue, validate};
use tear_pbt::prelude::*;

fn check(key: &str, raw: &str, valid: bool) {
    let mut doc = toml_edit::DocumentMut::new();
    doc[key] = toml_edit::value(raw);
    assert_eq!(
        validate(&settings_schema(), key, &SettingValue::String(raw.into())).is_ok(),
        valid,
        "UI {key}: {raw:?}"
    );
    assert_eq!(
        toml::from_str::<Settings>(&doc.to_string()).is_ok(),
        valid,
        "TOML {key}: {raw:?}"
    );
}
#[tear_pbt::test]
fn aws_settings_agree() {
    let cases = (
        gens::constant_from([
            "example.awsapps.com/start",
            "org.portal.eu-west-1.app.aws",
            "start.us-gov-west-1.us-gov-home.awsapps.com/directory/org",
        ]),
        gens::constant_from(["", " ", "\t\u{2003}"]),
        gens::usize_range(0..=4),
        gens::constant_from(["us-east-1", "eu-west-2", "us-gov-west-1"]),
        gens::constant_from(["", "ap-south-1", "us-gov-east-1"]),
        gens::constant_from([
            "us-1",
            "US-east-1",
            "us-east-x",
            "us--1",
            "usa-west-1",
            "us-east-",
            "us-east-1/",
            "us-abcdefghijklmnopqrstuvwxyzabc-1",
        ]),
    );
    property(cases, |_, (host, pad, n, region, console, bad)| {
        let url = format!("https://{host}");
        let raw = format!("{pad}{url}{}{pad}", "/".repeat(n));
        let mut doc = toml_edit::DocumentMut::new();
        for (key, value) in [
            ("start_url", raw),
            ("region", format!("{pad}{region}{pad}")),
            ("default_console_region", format!("{pad}{console}{pad}")),
        ] {
            check(key, &value, true);
            check(key, pad, true);
            doc[key] = toml_edit::value(value);
        }
        let got: Settings = toml::from_str(&doc.to_string()).unwrap();
        assert_eq!(got.start_url.as_deref(), Some(url.as_str()));
        assert_eq!(got.region.as_deref(), Some(region));
        assert_eq!(
            got.default_console_region.as_deref(),
            (!console.is_empty()).then_some(console)
        );
        for invalid in [
            format!("http://{host}"),
            format!("{url}?x"),
            format!("{url}#x"),
            format!("https://user@{host}"),
            format!("https://user:pw@{host}"),
            "https://".into(),
        ] {
            check("start_url", &invalid, false);
        }
        for key in ["region", "default_console_region"] {
            check(key, bad, false);
        }
        check(&format!("unknown_{n}"), region, false);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
