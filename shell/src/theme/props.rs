//! Catalogue and appearance-matching properties over the real theme and
//! config code: every ID round-trips through its slug, and every one of the
//! 169 theme/icon-set pairs resolves the same through `Appearance::icons`
//! and through `[appearance]` config decoding.
use super::{Appearance, ThemeId, blend, contrast, painted};
use crate::config::Config;
use rune::{El, el};
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn appearance_catalogue_round_trips() {
    let generator = gens::tuple((
        gens::constant_from(ThemeId::ALL),
        gens::constant_from(["upper", "suffix", "empty", "space"]),
    ));
    property(generator, |_, (id, mutation)| {
        assert_eq!(ThemeId::parse(id.slug()), Some(id), "parse slug of {id:?}");
        assert_eq!(id.theme().id, id, "theme of {id:?} is itself");
        assert_eq!(id.theme().slug, id.slug(), "catalogue slug of {id:?}");
        assert!(!id.theme().name.is_empty(), "{id:?} has a display name");
        assert_eq!(
            ThemeId::ALL.iter().filter(|t| **t == id).count(),
            1,
            "{id:?} appears once in ALL"
        );
        let mutated = match mutation {
            "upper" => id.slug().to_uppercase(),
            "suffix" => format!("{}-x", id.slug()),
            "empty" => String::new(),
            _ => format!(" {}", id.slug()),
        };
        assert_ne!(
            ThemeId::parse(&mutated),
            Some(id),
            "mutated slug {mutated:?} must not parse as {id:?}"
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn appearance_matching_covers_all_theme_icon_pairs() {
    // One generated theme per case; icon choices sweep every pair (169 total).
    let generator = gens::constant_from(ThemeId::ALL);
    property(generator, |_, theme| {
        let mut options = vec![None];
        options.extend(ThemeId::ALL.iter().copied().map(Some));
        for icon_set in options {
            let appearance = Appearance { theme, icon_set };
            let expected_icons = icon_set.unwrap_or(theme);
            assert_eq!(
                appearance.icons(),
                expected_icons,
                "icons for theme={theme:?} icon_set={icon_set:?}"
            );
            let mut text = format!("[appearance]\ntheme='{}'\n", theme.slug());
            if let Some(icon) = icon_set {
                text += &format!("icon_set='{}'\n", icon.slug());
            }
            let config = Config::parse(&text);
            assert_eq!(
                config.appearance, appearance,
                "decoded appearance for theme={theme:?} icon_set={icon_set:?}"
            );
            assert_eq!(
                config.appearance.icons(),
                expected_icons,
                "decoded icons for theme={theme:?} icon_set={icon_set:?}"
            );
            assert!(!config.section_errors.contains_key("appearance"));
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn appearance_invalid_fields_keep_valid_siblings() {
    let generator = gens::tuple((
        gens::constant_from(ThemeId::ALL),
        gens::constant_from(["theme", "icons", "both", "theme-int", "nontable", "unknown"]),
    ));
    property(generator, |_, (theme, kind)| {
        let slug = theme.slug();
        let (text, want_theme, want_icon, want_error) = match kind {
            "theme" => (
                format!("[appearance]\ntheme='nope'\nicon_set='{slug}'\n"),
                ThemeId::Arcane,
                Some(theme),
                true,
            ),
            "icons" => (
                format!("[appearance]\ntheme='{slug}'\nicon_set='nope'\n"),
                theme,
                None,
                true,
            ),
            "both" => (
                "[appearance]\ntheme='nope'\nicon_set='nah'\n".to_string(),
                ThemeId::Arcane,
                None,
                true,
            ),
            "theme-int" => (
                format!("[appearance]\ntheme=1\nicon_set='{slug}'\n"),
                ThemeId::Arcane,
                Some(theme),
                true,
            ),
            "nontable" => (
                "appearance='private'\n".to_string(),
                ThemeId::Arcane,
                None,
                true,
            ),
            _ => (
                format!("[appearance]\ntheme='{slug}'\nextra='private'\n"),
                theme,
                None,
                false,
            ),
        };
        let config = Config::parse(&text);
        assert_eq!(
            config.appearance.theme, want_theme,
            "theme for [{kind}] {text:?}"
        );
        assert_eq!(
            config.appearance.icon_set, want_icon,
            "icon_set for [{kind}] {text:?}"
        );
        assert_eq!(
            config.appearance.icons(),
            want_icon.unwrap_or(want_theme),
            "icons for [{kind}] {text:?}"
        );
        assert_eq!(
            config.section_errors.contains_key("appearance"),
            want_error,
            "appearance error for [{kind}] {text:?}"
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

/// Contact-sheet surfaces on the real paint elements: intended gradients
/// are non-flat (vertical or slanted), all else flat, and text drawn on
/// each surface stays at 4.5:1 on every actual stop.
#[tear_pbt::test]
fn appearance_contact_sheet_surfaces_readable_on_actual_paint() {
    let generator = gens::constant_from(ThemeId::ALL);
    property(generator, |_, id| {
        let theme = id.theme();
        let c = &theme.colors;
        // Returns the surface colours, asserting the expected paint kind:
        // Some(true) vertical gradient, Some(false) slanted, None flat.
        let check_surface = |what: &str, elm: &El, want: Option<bool>| -> Vec<u32> {
            let colors = painted(elm);
            match want {
                None => assert!(
                    colors.len() <= 1,
                    "{id:?} {what} must be flat, got {colors:?}"
                ),
                Some(vertical) => {
                    assert!(
                        colors.windows(2).any(|pair| pair[0] != pair[1]),
                        "{id:?} {what} must be a non-flat gradient, got {colors:?}"
                    );
                    let angle = match elm.vis.cold.radial.as_ref().map(|g| g.geometry) {
                        Some(rune::el::GradientGeometry::Linear { angle }) => angle,
                        _ => panic!("{id:?} {what} gradient is not linear"),
                    };
                    let pi = std::f32::consts::PI;
                    if vertical {
                        assert!(
                            (angle - pi).abs() < 0.01,
                            "{id:?} {what} angle {angle} is not vertical"
                        );
                    } else {
                        assert!(
                            angle > std::f32::consts::FRAC_PI_2 + 0.05 && angle < pi - 0.05,
                            "{id:?} {what} angle {angle} is not slanted"
                        );
                    }
                }
            }
            colors
        };
        let window = check_surface(
            "window",
            &theme.paint_window(el()),
            match id {
                ThemeId::CutGlass => Some(true),
                ThemeId::Astral => Some(false),
                _ => None,
            },
        );
        assert!(!window.is_empty(), "{id:?} window is transparent");
        // A transparent header/footer shows the window behind it.
        let on_window = |colors: Vec<u32>| {
            if colors.is_empty() {
                window.clone()
            } else {
                colors
            }
        };
        let header = on_window(check_surface(
            "header",
            &theme.paint_header(el()),
            match id {
                ThemeId::Miniatures => Some(true),
                ThemeId::Occult | ThemeId::Astral => Some(false),
                _ => None,
            },
        ));
        let footer = on_window(check_surface(
            "footer",
            &theme.paint_footer(el()),
            match id {
                ThemeId::Miniatures => Some(true),
                _ => None,
            },
        ));
        let selected = check_surface(
            "selected",
            &theme.selected(el()),
            match id {
                ThemeId::Miniatures => Some(true),
                ThemeId::CutGlass | ThemeId::Astral | ThemeId::Arcane => Some(false),
                _ => None,
            },
        );
        let keycap = check_surface(
            "keycap",
            &theme.keycap("Esc", false),
            match id {
                ThemeId::Miniatures => Some(true),
                _ => None,
            },
        );
        assert!(!selected.is_empty(), "{id:?} selected is transparent");
        assert!(!keycap.is_empty(), "{id:?} keycap is transparent");

        let check = |what: &str, fg_name: &str, fg: u32, bg: u32| {
            let ratio = contrast(fg, bg);
            assert!(
                ratio >= 4.5,
                "{id:?} {what}: {fg_name} {fg:06x} on {bg:06x} is {ratio:.2}:1, want >= 4.5:1"
            );
        };
        let attentions = [
            c.attention_important,
            c.attention_time_sensitive,
            c.attention_critical,
        ];
        for (what, bgs, fgs) in [
            (
                "window",
                &window[..],
                [("strong", c.text_strong), ("muted", c.text_muted)],
            ),
            (
                "selected",
                &selected[..],
                [
                    ("on_selection", c.on_selection),
                    ("selected_muted", c.selected_muted),
                ],
            ),
        ] {
            for &bg in bgs {
                for (fg_name, fg) in fgs {
                    check(what, fg_name, fg, bg);
                    check(
                        &format!("{what} 8% wash"),
                        fg_name,
                        fg,
                        blend(0xffffff, bg, 0.08),
                    );
                    for attention in attentions {
                        check(
                            &format!("{what} 10% sweep"),
                            fg_name,
                            fg,
                            blend(attention, bg, 0.10),
                        );
                    }
                }
            }
        }
        for &bg in &header {
            check("header", "strong", c.text_strong, bg);
            check("header", "muted", c.text_muted, bg);
            check("header", "placeholder", c.placeholder, bg);
        }
        for &bg in &footer {
            check("footer", "strong", c.text_strong, bg);
            check("footer", "muted", c.text_muted, bg);
        }
        for &bg in &keycap {
            check("keycap", "strong", c.text_strong, bg);
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
