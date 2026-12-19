//! Installed version on the Updates page.
use super::{SIZE, app, fixture};
use crate::overflow_props::check_bounds;
use rune::{Env, runtime::ElementInfo};
use semver::{BuildMetadata, Prerelease, Version};
use tear_pbt::prelude::*;

const LABEL: &str = "Installed version";

pub(super) fn versions() -> Gen<Version> {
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

pub(super) fn live(e: &ElementInfo) -> bool {
    !e.exiting && e.rect[2] > 0.
}

fn matches_name_or_text(e: &ElementInfo, name: &str) -> bool {
    live(e) && (e.accessible_name.as_deref() == Some(name) || e.text.as_deref() == Some(name))
}

fn unique<'a>(elements: &'a [ElementInfo], name: &str) -> &'a ElementInfo {
    let mut found = elements.iter().filter(|e| matches_name_or_text(e, name));
    let first = found.next().unwrap_or_else(|| panic!("missing {name}"));
    assert!(found.next().is_none(), "duplicate {name}");
    assert_eq!(
        first.accessible_name.as_deref(),
        Some(name),
        "accessible name"
    );
    assert_eq!(first.text.as_deref(), Some(name), "rendered text");
    first
}

pub(super) const LONG_VERSION: &str =
    "1.2.3-alpha.preview.candidate.42+build.linux.x86-64.20261219";

pub(super) fn assert_version_row(
    elements: &[ElementInfo],
    (width, height): (f32, f32),
    page: &str,
    version: &Version,
) {
    check_bounds(elements, width, page);
    let expected = format!("v{version}");
    if page != "updates" {
        for name in [LABEL, &expected] {
            assert!(
                !elements.iter().any(|e| matches_name_or_text(e, name)),
                "{name} on {page}"
            );
        }
        return;
    }
    let label = unique(elements, LABEL);
    let value = unique(elements, &expected);
    let channel = unique(elements, "Release channel");
    // check_bounds skips static text.
    for e in [label, value, channel] {
        let [x, y, w, h] = e.rect;
        assert!(
            h > 0. && x >= -0.5 && x + w <= width + 0.5 && y >= 0. && y + h <= height,
            "{:?} {:?} outside {width}x{height}",
            e.text,
            e.rect
        );
    }
    assert!(
        label.rect[0] + label.rect[2] <= value.rect[0],
        "label overlaps {expected}"
    );
    for e in [label, value] {
        assert!(
            e.rect[1] + e.rect[3] <= channel.rect[1],
            "{:?} must precede Release channel",
            e.text
        );
    }
    assert!(
        value.rect[2] <= 300.5,
        "{expected} exceeds 300 px: {:?}",
        value.rect
    );
    if (version.major, version.minor, version.patch) == (u64::MAX, u64::MAX, u64::MAX)
        || expected.strip_prefix('v') == Some(LONG_VERSION)
    {
        assert!(value.rect[3] > label.rect[3], "{expected} did not wrap");
    }
}

#[tear_pbt::test]
fn installed_version_layout() {
    let prefs = fixture();
    let updates = prefs.page_index("updates");
    let pages = gens::one_of([
        gens::constant(updates),
        gens::usize_range(0..=prefs.pages.len() - 1),
    ]);
    let widths = gens::constant_from([760., SIZE.0]);
    let report = property((versions(), pages, widths), |cx, (version, page, width)| {
        let mut rt = app().headless_runtime((width, SIZE.1), Env::new(true, 1.));
        rt.update(|s, _| {
            s.version = version.clone();
            s.page = page;
        });
        rt.frame(0.02);
        let id = rt.state.pages[page].id;
        assert_version_row(&rt.elements(), rt.viewport(), id, &version);
        if id == "updates" {
            cx.collect("updates");
            if !version.pre.is_empty() {
                cx.collect("updates prerelease");
            }
            if !version.build.is_empty() {
                cx.collect("updates build");
            }
            if version.pre.is_empty() && version.build.is_empty() {
                cx.collect("updates plain");
            }
        } else {
            cx.collect("other page");
        }
    })
    .cover("updates", 1.)
    .cover("other page", 1.)
    .cover("updates plain", 0.5)
    .cover("updates prerelease", 0.5)
    .cover("updates build", 0.5)
    .example((Version::new(u64::MAX, u64::MAX, u64::MAX), updates, 760.))
    .example((LONG_VERSION.parse().unwrap(), updates, 760.))
    .runs(32)
    .max_shrink_trials(48)
    .slow_case_ms(Some(8_000))
    .total_generation_timeout_ms(Some(60_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
