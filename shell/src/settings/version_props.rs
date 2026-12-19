//! Installed version on the Updates page.
use super::{Preferences, SIZE, app};
use crate::overflow_props::check_bounds;
use rune::{Env, Runtime, runtime::ElementInfo};
use semver::{BuildMetadata, Prerelease, Version};
use tear_pbt::prelude::*;

const LABEL: &str = "Installed version";

fn versions() -> Gen<Version> {
    let number = || gens::one_of([gens::u64_range(0..=20), gens::constant_from([0, u64::MAX])]);
    let suffix = || {
        let id = gens::constant_from(["0", "42", "dev", "alpha", "rc", "x-1"]);
        gens::one_of([
            gens::constant(String::new()),
            gens::vec(id, 1..=4).map(|ids| ids.join(".")),
        ])
    };
    gens::tuple((number(), number(), number(), suffix(), suffix())).map(
        |(major, minor, patch, pre, build)| Version {
            major,
            minor,
            patch,
            pre: Prerelease::new(&pre).unwrap(),
            build: BuildMetadata::new(&build).unwrap(),
        },
    )
}

fn widths() -> Gen<f32> {
    gens::constant_from([760., SIZE.0])
}

fn runtime(width: f32) -> Runtime<Preferences> {
    app().headless_runtime((width, SIZE.1), Env::new(true, 1.))
}

fn live(e: &ElementInfo) -> bool {
    !e.exiting && e.rect[2] > 0.
}

fn unique<'a>(elements: &'a [ElementInfo], name: &str) -> &'a ElementInfo {
    let mut found = elements
        .iter()
        .filter(|e| live(e) && e.accessible_name.as_deref() == Some(name));
    let first = found.next().unwrap_or_else(|| panic!("missing {name}"));
    assert!(found.next().is_none(), "duplicate {name}");
    first
}

#[tear_pbt::test]
fn installed_version_layout() {
    let rt = runtime(SIZE.0);
    let pages = gens::one_of([
        gens::constant(rt.state.page_index("updates")),
        gens::usize_range(0..=rt.state.pages.len() - 1),
    ]);
    let report = property(
        (versions(), pages, widths()),
        |cx, (version, page, width)| {
            if !version.pre.is_empty() {
                cx.collect("prerelease");
            }
            if !version.build.is_empty() {
                cx.collect("build");
            }
            if version.pre.is_empty() && version.build.is_empty() {
                cx.collect("plain");
            }
            let expected = format!("v{version}");
            let mut rt = runtime(width);
            rt.update(|s, _| {
                s.version = version;
                s.page = page;
            });
            rt.frame(0.02);
            let elements = rt.elements();
            let id = rt.state.pages[page].id;
            check_bounds(&elements, width, id);
            if id == "updates" {
                cx.collect("updates");
                let label = unique(&elements, LABEL);
                let value = unique(&elements, &expected);
                let channel = unique(&elements, "Release channel");
                // check_bounds skips static text.
                for e in [label, value] {
                    let [x, y, w, h] = e.rect;
                    assert!(
                        x >= -0.5 && x + w <= width + 0.5 && y >= 0. && y + h <= SIZE.1,
                        "{:?} {:?} outside {width}",
                        e.text,
                        e.rect
                    );
                }
                assert!(
                    label.rect[0] + label.rect[2] <= value.rect[0],
                    "label overlaps {expected}"
                );
                assert!(
                    value.rect[1] + value.rect[3] <= channel.rect[1],
                    "{expected} must precede Release channel"
                );
            } else {
                cx.collect("other page");
                for name in [LABEL, &expected] {
                    assert!(
                        !elements
                            .iter()
                            .any(|e| live(e) && e.accessible_name.as_deref() == Some(name)),
                        "{name} on {id}"
                    );
                }
            }
        },
    )
    .cover("updates", 1.)
    .cover("other page", 1.)
    .cover("plain", 1.)
    .cover("prerelease", 1.)
    .cover("build", 1.)
    .example((
        Version::new(u64::MAX, u64::MAX, u64::MAX),
        rt.state.page_index("updates"),
        760.,
    ))
    .runs(32)
    .max_shrink_trials(48)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[tear_pbt::test]
fn installed_version_round_trip() {
    property((versions(), widths()), |_, (version, width)| {
        let mut rt = runtime(width);
        rt.update(|s, _| {
            s.page = s.page_index("updates");
            s.version = version;
        });
        rt.frame(0.02);
        let elements = rt.elements();
        let raw = elements
            .iter()
            .filter(|e| live(e))
            .filter_map(|e| e.text.as_deref())
            .find_map(|text| {
                text.strip_prefix('v')
                    .filter(|s| s.starts_with(|c: char| c.is_ascii_digit()))
            })
            .expect("missing v-prefixed version");
        assert_eq!(Version::parse(raw).unwrap(), rt.state.version);
    })
    .runs(20)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
}

#[tear_pbt::test]
fn installed_version_defaults_to_running_version() {
    property(widths(), |_, width| {
        let mut rt = runtime(width);
        rt.update(|s, _| s.page = s.page_index("updates"));
        rt.frame(0.02);
        unique(
            &rt.elements(),
            &format!("v{}", crate::update::running_version()),
        );
    })
    .runs(2)
    .check();
}
