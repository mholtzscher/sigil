//! Symbol coverage: every built-in name renders nonempty in every set,
//! cache switches (cold and warm) return the same raster, unknown names
//! fall back, and each mark contrasts with the backgrounds it can sit on.
use super::*;
use crate::theme::{blend, contrast, painted};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tear_pbt::prelude::*;

const UNKNOWN: &str = "unknown-symbol-xyz";

fn raster(set: ThemeId) -> u32 {
    if set == ThemeId::Classic { 18 } else { 28 }
}

fn cached(symbols: &Symbols, set: ThemeId, name: &str) -> (Vec<u8>, [u32; 2]) {
    let image = symbols
        .0
        .borrow()
        .get(&(set, name, raster(set)))
        .cloned()
        .unwrap_or_else(|| panic!("no cached image for {set:?}/{name}"));
    let size = image.wait().expect("symbol failed to decode");
    let (_, _, rgba) = image
        .pixels()
        .to_rgba()
        .unwrap_or_else(|| panic!("no raster readback for {set:?}/{name}"));
    (rgba, size)
}

fn nonblank(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0)
}

/// Share of visible (alpha>=128) weight whose colour, blended over bg
/// at its own alpha, reaches 3:1 against bg. The required share
/// depends on the mark kind; see `floor`.
fn readable_share(rgba: &[u8], bg: u32) -> f64 {
    let (mut total, mut good) = (0f64, 0f64);
    for px in rgba.as_chunks::<4>().0.iter().filter(|px| px[3] >= 128) {
        let alpha = f64::from(px[3]) / 255.0;
        let fg = (u32::from(px[0]) << 16) | (u32::from(px[1]) << 8) | u32::from(px[2]);
        total += alpha;
        if contrast(blend(fg, bg, alpha), bg) >= 3.0 {
            good += alpha;
        }
    }
    if total > 0.0 { good / total } else { 0.0 }
}

/// Minimum readable share by mark kind. Line/silhouette marks carry
/// their meaning in the glyph itself, drawn in essentially one ink, so
/// a majority of the visible weight must clear 3:1 on every row
/// background; the allowance below a full share covers anti-aliased
/// edges and a secondary detail ink that reads against the main ink
/// (Mon's dark interior marks, Swiss black-on-accent details), not
/// against the background. Multitone pictorial marks (facets,
/// gradients, dimensional objects, folded planes) carry meaning in
/// internal detail against their own mid-tones, and their dark
/// outlines, shadows and gradient ends intentionally fall below 3:1
/// against row backgrounds, so only the brightest interior detail is
/// contracted: at least a tenth of the visible weight clears 3:1.
/// Measured minima today: line sets 0.50-0.87, pictorial sets 0.14-0.48.
const LINE_FLOOR: f64 = 0.50;
const PICTORIAL_FLOOR: f64 = 0.10;

fn floor(set: ThemeId) -> f64 {
    match set {
        ThemeId::Arcane
        | ThemeId::Classic
        | ThemeId::Graphite
        | ThemeId::Mon
        | ThemeId::Risograph
        | ThemeId::Sigils
        | ThemeId::Swiss => LINE_FLOOR,
        ThemeId::Astral
        | ThemeId::CutGlass
        | ThemeId::Industrial
        | ThemeId::Miniatures
        | ThemeId::Occult
        | ThemeId::Origami => PICTORIAL_FLOOR,
    }
}

fn classic_background(name: &str) -> u32 {
    match artwork(ThemeId::Classic, name) {
        Some(Artwork::Tile { background, .. }) => background,
        other => panic!("classic {name} is not a tile: {}", other.is_some()),
    }
}

#[test]
fn appearance_all_312_render_nonblank_and_contrast() {
    assert_eq!(NAMES.len(), 24, "built-in symbol count");
    let distinct: HashSet<_> = NAMES.iter().collect();
    assert_eq!(distinct.len(), 24, "built-in names are distinct");

    let cache = ImageCache::new(Arc::new(|| {}));
    let symbols = Symbols::default();
    let mut first: HashMap<(ThemeId, &str), Vec<u8>> = HashMap::new();

    for set in ThemeId::ALL {
        for &name in NAMES {
            let tile = symbols.tile(&cache, set, name, true);
            assert!(tile.is_some(), "known symbol renders: {set:?}/{name}");
            let (rgba, size) = cached(&symbols, set, name);
            assert!(
                size[0] > 0 && size[1] > 0,
                "raster size for {set:?}/{name}: {size:?}"
            );
            assert!(nonblank(&rgba), "nonblank raster for {set:?}/{name}");
            first.insert((set, name), rgba);
        }
        assert!(
            symbols.tile(&cache, set, UNKNOWN, true).is_none(),
            "unknown name falls back in {set:?}"
        );
    }
    assert_eq!(first.len(), 312, "13 sets x 24 names");
    assert_eq!(
        first.values().collect::<HashSet<_>>().len(),
        312,
        "every set/name raster is distinct"
    );

    // Warm pass: a second render returns the identical raster.
    for set in ThemeId::ALL {
        for &name in NAMES {
            assert!(symbols.tile(&cache, set, name, true).is_some());
            let (rgba, _) = cached(&symbols, set, name);
            assert_eq!(
                &rgba,
                &first[&(set, name)],
                "warm raster for {set:?}/{name}"
            );
        }
    }

    let mut failures: Vec<String> = Vec::new();
    // All 169 theme/set pairs: readable on window, selected/backing and solid
    // anchor paints; Classic marks on their own tile colour.
    for theme in ThemeId::ALL {
        let th = theme.theme();
        let palette = &th.colors;
        let mut backgrounds: Vec<(&str, u32)> = painted(&th.paint_window(rune::el()))
            .into_iter()
            .map(|bg| ("normal", bg))
            .collect();
        assert!(!backgrounds.is_empty(), "window paint for {theme:?}");
        backgrounds.push(("other", palette.window));
        match th.selected_icon_backing() {
            Some(bg) => backgrounds.push(("selected-backing", bg)),
            None => {
                let selected = painted(&th.selected(rune::el()));
                assert!(!selected.is_empty(), "selected paint for {theme:?}");
                backgrounds.extend(selected.into_iter().map(|bg| ("selected", bg)));
                // Grid cells fill with the solid selection shade instead
                // of the selected-row paint, so unbacked icons sit on it.
                backgrounds.push(("other", palette.selection));
            }
        }
        let mut seen: HashSet<u32> = HashSet::new();
        backgrounds.retain(|&(_, bg)| seen.insert(bg));
        for set in ThemeId::ALL {
            for &name in NAMES {
                let rgba = &first[&(set, name)];
                let classic = [("classic-tile", classic_background(name))];
                let surfaces: &[(&str, u32)] = if set == ThemeId::Classic {
                    &classic
                } else {
                    &backgrounds
                };
                let floor = floor(set);
                for &(label, bg) in surfaces {
                    let share = readable_share(rgba, bg);
                    if share < floor {
                        failures.push(format!(
                            "{label} share {share:.2} below {floor:.2} theme {theme:?} set {set:?} name {name} bg {bg:06x}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} contrast failures (first 10):\n{}",
        failures.len(),
        failures
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn appearance_chevron_tinted_by_theme() {
    let cache = ImageCache::new(Arc::new(|| {}));
    let symbols = Symbols::default();
    for theme in ThemeId::ALL {
        assert!(
            symbols.chevron(&cache, theme, true).is_some(),
            "chevron renders for {theme:?}"
        );
        assert!(
            chevron_svg(theme).contains(&format!("#{:06x}", theme.theme().colors.text_muted)),
            "chevron tint for {theme:?}"
        );
        let image = symbols
            .0
            .borrow()
            .get(&(theme, "chevron-down", 14))
            .cloned()
            .expect("chevron cached under window theme");
        image.wait().expect("chevron decodes");
        let (_, _, rgba) = image.pixels().to_rgba().expect("chevron raster");
        assert!(nonblank(&rgba), "chevron nonblank for {theme:?}");
    }
}

#[tear_pbt::test]
fn appearance_symbol_cache_switches() {
    let steps = gens::vec(
        gens::tuple((
            gens::u8_range(0..=12),
            gens::u8_range(0..=24),
            gens::u8_range(0..=12),
            gens::bool(),
            gens::bool(),
        )),
        1..=12,
    );
    property(steps, |_, steps| {
        assert_eq!(NAMES.len(), 24, "built-in symbol count");
        let cache = ImageCache::new(Arc::new(|| {}));
        let mut symbols = Symbols::default();
        let mut expected: HashMap<(ThemeId, &'static str), Vec<u8>> = HashMap::new();
        let mut expected_chevron: HashMap<ThemeId, Vec<u8>> = HashMap::new();
        for (set_ix, name_ix, theme_ix, fixture, reset) in steps {
            if reset {
                // Cold Symbols cache over the warm Rune cache.
                symbols = Symbols::default();
            }
            let set = ThemeId::ALL[usize::from(set_ix)];
            let theme = ThemeId::ALL[usize::from(theme_ix)];
            if name_ix < 24 {
                let name = NAMES[usize::from(name_ix)];
                assert!(
                    symbols.tile(&cache, set, name, fixture).is_some(),
                    "known symbol renders: {set:?}/{name}"
                );
                let (rgba, size) = cached(&symbols, set, name);
                assert!(size[0] > 0 && size[1] > 0, "raster size for {set:?}/{name}");
                assert!(nonblank(&rgba), "nonblank raster for {set:?}/{name}");
                assert_eq!(
                    expected.entry((set, name)).or_insert(rgba),
                    &cached(&symbols, set, name).0,
                    "cache switch returns same raster for {set:?}/{name}"
                );
            } else {
                assert!(
                    symbols.tile(&cache, set, UNKNOWN, fixture).is_none(),
                    "unknown name falls back in {set:?}"
                );
                assert!(
                    !symbols
                        .0
                        .borrow()
                        .contains_key(&(set, UNKNOWN, raster(set))),
                    "unknown name not cached in {set:?}"
                );
            }
            assert!(
                symbols.chevron(&cache, theme, fixture).is_some(),
                "chevron renders for {theme:?}"
            );
            assert!(
                chevron_svg(theme).contains(&format!("#{:06x}", theme.theme().colors.text_muted)),
                "chevron tinted by window theme {theme:?}"
            );
            let image = symbols
                .0
                .borrow()
                .get(&(theme, "chevron-down", 14))
                .cloned()
                .expect("chevron cached under window theme");
            image.wait().expect("chevron decodes");
            let (_, _, rgba) = image.pixels().to_rgba().expect("chevron raster");
            assert!(nonblank(&rgba), "chevron nonblank for {theme:?}");
            assert_eq!(
                expected_chevron.entry(theme).or_insert(rgba),
                &image.pixels().to_rgba().expect("chevron raster").2,
                "chevron switch returns same raster for {theme:?}"
            );
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
