//! Catalogue and appearance-matching properties over the real theme and
//! config code: every ID round-trips through its slug, and every one of the
//! 169 theme/icon-set pairs resolves the same through `Appearance::icons`
//! and through `[appearance]` config decoding.
use super::{Appearance, ThemeId, blend, contrast, painted};
use crate::config::Config;
use rune::el;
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

/// These expectations come from the contact sheet, not the palette under test.
#[tear_pbt::test]
fn appearance_contact_sheet_surfaces_readable_on_actual_paint() {
    use ThemeId::*;
    #[derive(Clone, Copy, Debug)]
    enum Finish {
        Bare,
        Flat,
        Vertical,
        Slanted,
    }
    use Finish::*;

    property(gens::constant_from(ThemeId::ALL), |_, id| {
        let theme = id.theme();
        let c = &theme.colors;
        // Window, header, footer, selected row, secondary key.
        let expected = match id {
            CutGlass => [Vertical, Bare, Flat, Slanted, Flat],
            Miniatures => [Flat, Vertical, Vertical, Vertical, Vertical],
            Occult => [Flat, Slanted, Flat, Flat, Flat],
            Astral => [Slanted, Slanted, Flat, Slanted, Flat],
            Arcane => [Flat, Flat, Flat, Slanted, Flat],
            Classic => [Flat, Bare, Bare, Flat, Flat],
            Sigils | Graphite | Industrial | Risograph | Swiss | Mon | Origami => [Flat; 5],
        };
        let panel = theme.paint_window(el());
        let window = painted(&panel);
        let strong = ("strong", c.text_strong);
        let muted = ("muted", c.text_muted);
        let normal = &[strong, muted][..];
        let header = &[strong, muted, ("placeholder", c.placeholder)];
        let selected = &[
            ("on_selection", c.on_selection),
            ("selected_muted", c.selected_muted),
        ];
        let surfaces = [
            ("window", panel, normal, true),
            ("header", theme.paint_header(el()), header, false),
            ("footer", theme.paint_footer(el()), normal, false),
            ("selected", theme.selected(el()), selected, true),
            ("keycap", theme.keycap("Esc", false), &[strong], false),
        ];
        for ((name, element, foregrounds, interactive), finish) in
            surfaces.into_iter().zip(expected)
        {
            let stops = painted(&element);
            let correct = match finish {
                Bare => stops.is_empty(),
                Flat => stops.len() == 1,
                Vertical | Slanted => {
                    let Some(rune::el::GradientGeometry::Linear { angle }) =
                        element.vis.cold.radial.as_ref().map(|g| g.geometry)
                    else {
                        panic!("{id:?} {name} needs a linear gradient")
                    };
                    let pi = std::f32::consts::PI;
                    let direction = if matches!(finish, Vertical) {
                        (angle - pi).abs() < 0.01
                    } else {
                        angle > pi / 2. + 0.05 && angle < pi - 0.05
                    };
                    assert!(
                        direction,
                        "{id:?} {name} expected {finish:?}, got angle {angle}"
                    );
                    stops.windows(2).any(|pair| pair[0] != pair[1])
                }
            };
            assert!(correct, "{id:?} {name} expected {finish:?}, got {stops:?}");
            let backgrounds = if stops.is_empty() { &window } else { &stops };
            for &bg in backgrounds {
                for &(role, fg) in foregrounds {
                    let check = |layer: &str, bg| {
                        let ratio = contrast(fg, bg);
                        assert!(
                            ratio >= 4.5,
                            "{id:?} {name} {layer}: {role} {fg:06x} on {bg:06x} is {ratio:.2}:1"
                        );
                    };
                    check("base", bg);
                    if interactive {
                        check("8% wash", blend(0xffffff, bg, 0.08));
                        for tint in [
                            c.attention_important,
                            c.attention_time_sensitive,
                            c.attention_critical,
                        ] {
                            check("10% sweep", blend(tint, bg, 0.10));
                        }
                    }
                }
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
