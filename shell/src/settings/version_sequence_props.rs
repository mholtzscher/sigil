//! The installed version belongs to the window, even when settings are rebuilt.
use super::*;
use rune::{Env, Runtime};
use semver::Version;
use std::{fs, rc::Rc};
use tear_pbt::prelude::*;

fn versions() -> Gen<Version> {
    let part = || gens::u8_range(0..=9);
    gens::tuple((part(), part(), part(), gens::bool(), gens::bool())).map(
        |(a, b, c, dev, build)| {
            let mut v = Version::new(a.into(), b.into(), c.into());
            if dev {
                v.pre = format!("dev.{c}").parse().unwrap();
            }
            if build {
                v.build = format!("build.{b}").parse().unwrap();
            }
            v
        },
    )
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Select(usize),
    Updates,
    Stable,
    Dev,
    Check,
    Streamer,
    Notice,
    Broken,
    Reload,
    Resize,
}
use Op::*;

fn verify(rt: &mut Runtime<Preferences>, version: &Version, cx: &mut PropCx) {
    rt.frame(0.02);
    assert_eq!(&rt.state.version, version);
    let page = rt.state.pages[rt.state.page].id;
    let elements = rt.elements();
    let (width, height) = rt.viewport();
    let text = |label: &str| {
        elements
            .iter()
            .filter(|e| !e.exiting && e.text.as_deref() == Some(label))
            .map(|e| e.rect)
            .collect::<Vec<_>>()
    };
    let label = text("Installed version");
    let value = text(&format!("v{version}"));
    if page != "updates" {
        assert!(label.is_empty() && value.is_empty(), "version on {page}");
        return;
    }
    cx.collect("on updates");
    let channel = text("Release channel");
    assert_eq!(channel.len(), 1);
    assert_eq!(text("Check automatically").len(), 1);
    for row in [label, value] {
        assert_eq!(row.len(), 1, "version row: {row:?}");
        let [x, y, w, h] = row[0];
        assert!(
            w > 0. && h > 0. && x >= 0. && y >= 0. && x + w <= width && y + h <= height,
            "outside viewport: {row:?}"
        );
        assert!(y + h <= channel[0][1], "version below channel: {row:?}");
    }
}

fn exercise(cx: &mut PropCx, (version, ops): (Version, Vec<Op>)) {
    let (_dir, store) = tests::temporary("");
    let store = Rc::new(store);
    let writer = store.clone();
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.));
    rt.state.version = version.clone();
    rt.state.submit = Some(Box::new(move |edit| {
        writer
            .save(edit.page, &edit.schema, &edit.key, &edit.change, &[])
            .unwrap();
        Ok(())
    }));
    verify(&mut rt, &version, cx);
    for op in ops {
        let target = match op {
            Select(i) => Some(rt.state.pages[i].id),
            Updates | Stable | Dev | Check => Some("updates"),
            _ => None,
        };
        if let Some(id) = target {
            rt.click(&format!("page-{id}"));
            verify(&mut rt, &version, cx);
            assert_eq!(rt.state.pages[rt.state.page].id, id);
        }
        let kind = match op {
            Select(_) => "page",
            Updates => "updates",
            Stable | Dev | Check => {
                let p = rt.state.page;
                let broken = rt.state.pages[p].broken.is_some();
                let (key, expected, kind) = if matches!(op, Check) {
                    let index = rt.state.index("updates", "check");
                    let enabled = rt.state.row(index).value == V::Bool(true);
                    rt.click_by_role("switch", "Check automatically");
                    ("check", V::Bool(!enabled), "check")
                } else {
                    let name = if matches!(op, Dev) { "Dev" } else { "Stable" };
                    rt.click_by_role("button", name);
                    ("channel", V::String(name.to_lowercase()), name)
                };
                verify(&mut rt, &version, cx);
                let index = rt.state.index("updates", key);
                assert_eq!(rt.state.row(index).value, expected);
                if broken && !matches!(op, Stable) {
                    assert!(rt.state.pages[p].broken.is_none());
                    assert!(store::broken(&store.read().unwrap().0, "updates").is_none());
                    cx.collect("repaired");
                }
                // Desktop save completion refreshes the shortcut page too.
                let (config, _) = store.read().unwrap();
                rt.update(move |s, _| s.refresh_commands(s.manifests.clone(), &config));
                verify(&mut rt, &version, cx);
                kind
            }
            Streamer => {
                rt.update(|s, _| s.set_streamer(!s.streamer));
                "streamer"
            }
            Notice => {
                // A transient parse error leaves the last good settings in place.
                let path = store.path.as_ref().unwrap();
                let previous = fs::read(path).unwrap();
                fs::write(path, "[updates").unwrap();
                let error = store.read().err().expect("invalid TOML");
                fs::write(path, previous).unwrap();
                rt.update(move |s, _| s.notice = Some(error));
                "notice"
            }
            Broken | Reload => {
                let broken = matches!(op, Broken);
                let text = if broken {
                    "[updates]\nchannel = 1\n"
                } else {
                    "[updates]\nchannel = 'dev'\ncheck = false\n"
                };
                fs::write(store.path.as_ref().unwrap(), text).unwrap();
                let (config, raw) = store.read().unwrap();
                rt.update(move |s, _| {
                    s.merge_reload(s.reload_snapshot(), &config, &raw);
                    s.notice = None;
                    assert_eq!(s.pages[s.page_index("updates")].broken.is_some(), broken);
                });
                if broken { "broken" } else { "reload" }
            }
            Resize => {
                let width = if rt.viewport().0 == SIZE.0 {
                    760.
                } else {
                    SIZE.0
                };
                rt.set_viewport((width, SIZE.1), 1.);
                "resize"
            }
        };
        cx.collect(kind);
        if target.is_none() {
            verify(&mut rt, &version, cx);
        }
    }
}

#[tear_pbt::test]
fn installed_version_survives_settings_actions() {
    let op = gens::one_of([
        gens::usize_range(0..=fixture().pages.len() - 1).map(Select),
        gens::constant_from([Updates, Stable, Dev, Check]),
        gens::constant_from([Streamer, Notice, Broken, Reload, Resize]),
    ]);
    let mut prop = property((versions(), gens::vec(op, 1..=12)), exercise);
    for label in [
        "page",
        "updates",
        "Stable",
        "Dev",
        "check",
        "streamer",
        "notice",
        "broken",
        "reload",
        "resize",
        "on updates",
    ] {
        prop = prop.cover(label, 0.5);
    }
    let report = prop
        .example((
            "1.2.3-dev.4+build.5".parse().unwrap(),
            vec![
                Updates,
                Resize,
                Notice,
                Streamer,
                Broken,
                Check,
                Reload,
                Stable,
                Dev,
                Select(3),
            ],
        ))
        .runs(32)
        .slow_case_ms(Some(8_000))
        .total_generation_timeout_ms(Some(60_000))
        .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
