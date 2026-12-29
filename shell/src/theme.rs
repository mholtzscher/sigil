//! The shell's theme catalogue: thirteen immutable themes (the twelve studies
//! plus Classic) resolved from `[appearance]` config. Views take a `Theme`
//! (via `ThemeId::theme()`) and read named colour roles and radii from it.
//! Selection and keycap drawing live here so previews and production share
//! them. Only Classic symbol tiles and letter tiles keep their own
//! categorical colours (`symbols.rs`); the study marks are self-coloured.

mod styles;

use rune::{Color, El, el, row, text, tok::type_};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum ThemeId {
    CutGlass,
    Sigils,
    Miniatures,
    Graphite,
    Occult,
    Industrial,
    Risograph,
    Swiss,
    Mon,
    Astral,
    Origami,
    #[default]
    Arcane,
    Classic,
}

impl ThemeId {
    pub const ALL: [Self; 13] = [
        Self::CutGlass,
        Self::Sigils,
        Self::Miniatures,
        Self::Graphite,
        Self::Occult,
        Self::Industrial,
        Self::Risograph,
        Self::Swiss,
        Self::Mon,
        Self::Astral,
        Self::Origami,
        Self::Arcane,
        Self::Classic,
    ];

    pub fn parse(id: &str) -> Option<Self> {
        styles::THEMES.iter().find(|t| t.slug == id).map(|t| t.id)
    }

    pub fn theme(self) -> &'static Theme {
        // Catalogue order matches the declaration order above; the catalogue
        // property tests assert THEMES[i].id for every ThemeId.
        &styles::THEMES[self as usize]
    }

    pub fn slug(self) -> &'static str {
        self.theme().slug
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Appearance {
    pub theme: ThemeId,
    pub icon_set: Option<ThemeId>,
}

impl Appearance {
    pub fn icons(self) -> ThemeId {
        self.icon_set.unwrap_or(self.theme)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Palette {
    pub window: u32,
    pub sidebar: u32,
    pub header: u32,
    pub surface: u32,
    pub popover: u32,
    pub field: u32,
    pub border: u32,
    pub divider: u32,
    pub field_border: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub on_accent: u32,
    pub selection: u32,
    pub on_selection: u32,
    pub selected_muted: u32,
    pub popover_selection: u32,
    pub text_selection: u32,
    pub text_strong: u32,
    pub text_muted: u32,
    pub placeholder: u32,
    pub attention_important: u32,
    pub attention_time_sensitive: u32,
    pub attention_critical: u32,
    pub error: u32,
    pub error_border: u32,
    pub error_surface: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Theme {
    pub id: ThemeId,
    pub name: &'static str,
    pub slug: &'static str,
    pub colors: Palette,
    pub window_radius: f32,
    pub row_radius: f32,
    pub key_radius: f32,
}

// PI is top-to-bottom; 1.719686 is atan2(1, -0.15), the studies' diagonal.
const VERTICAL: f32 = std::f32::consts::PI;
const DIAGONAL: f32 = 1.719_686;

fn gradient<const N: usize>(el: El, angle: f32, colors: [u32; N]) -> El {
    el.linear_gradient(
        angle,
        std::array::from_fn::<(f32, Color), N, _>(|i| {
            (i as f32 / (N - 1).max(1) as f32, Color::srgb(colors[i]))
        }),
    )
}

impl Theme {
    fn metal(&self, el: El) -> El {
        gradient(el, VERTICAL, [self.colors.header, 0x2c2927])
    }

    pub fn paint_window(&self, el: El) -> El {
        match self.id {
            ThemeId::CutGlass => gradient(el, VERTICAL, [0x19253b, 0x111927, 0x0e1521]),
            ThemeId::Astral => gradient(el, DIAGONAL, [0x152047, 0x101935, 0x0d142a]),
            _ => el.fill(Color::srgb(self.colors.window)),
        }
    }

    // Classic keeps the plain window showing through: el is left untouched.
    pub fn paint_header(&self, el: El) -> El {
        match self.id {
            ThemeId::Classic => el,
            ThemeId::CutGlass => el.fill(Color::TRANSPARENT),
            ThemeId::Miniatures => self.metal(el),
            ThemeId::Occult => gradient(el, DIAGONAL, [0x372135, 0x291c31, 0x211829]),
            ThemeId::Astral => gradient(el, DIAGONAL, [0x1b3356, 0x17244b, 0x26244b]),
            _ => el.fill(Color::srgb(self.colors.header)),
        }
    }

    pub fn paint_footer(&self, el: El) -> El {
        match self.id {
            ThemeId::Classic => el,
            ThemeId::Miniatures => self.metal(el),
            _ => el.fill(Color::srgb(self.colors.header)),
        }
    }

    /// Tile behind a selected icon where the row fill would swallow the
    /// glyph: Swiss on its window colour, the rest on the selection shade.
    pub fn selected_icon_backing(&self) -> Option<u32> {
        match self.id {
            ThemeId::Swiss => Some(self.colors.window),
            ThemeId::CutGlass
            | ThemeId::Miniatures
            | ThemeId::Astral
            | ThemeId::Industrial
            | ThemeId::Origami => Some(self.colors.selection),
            _ => None,
        }
    }

    /// Style row as the selected entry: theme geometry and fill, plus the
    /// leading rail (or outline) that marks selection in this theme. Callers
    /// pair this with colors.on_selection / colors.selected_muted text.
    pub fn selected(&self, row: El) -> El {
        let c = &self.colors;
        let rail = |w: f32, fill: Color, top: f32, bottom: f32| {
            el().w(w)
                .radius(w / 2.)
                .fill(fill)
                .pin(Some(0.), Some(top), None, Some(bottom))
        };
        // A small rotated square: the diamond that ends the Arcane and Occult
        // outlines (rows are 44 pt, so 18 pt from the top centres a 7 pt mark).
        let diamond = |fill: Color| {
            el().size(7., 7.)
                .radius(1.)
                .fill(fill)
                .rotate(std::f32::consts::FRAC_PI_4)
        };
        // The selection shade stays underneath so solid surfaces share it.
        let row = row.radius(self.row_radius).fill(Color::srgb(c.selection));
        let row = match self.id {
            ThemeId::CutGlass => gradient(row, DIAGONAL, [0x234b72, 0x223450, 0x272f51]),
            ThemeId::Miniatures => gradient(row, VERTICAL, [0x37658f, 0x2d4f72]),
            ThemeId::Astral => gradient(row, DIAGONAL, [0x273e7c, 0x213963, 0x263153]),
            ThemeId::Arcane => gradient(row, DIAGONAL, [0x392d43, 0x2c2438]),
            ThemeId::Industrial => row.fill(Color::srgb(0x434446)),
            ThemeId::Origami => row.fill(Color::srgb(0x24494d)),
            _ => row,
        };
        match self.id {
            // Flat vermilion fill, square corners, no rail or outline.
            ThemeId::Swiss => row,
            // Gold diamond-ended outline around a dark plum fill.
            ThemeId::Occult => row
                .border(1., Color::srgb(c.accent))
                .child(diamond(Color::srgb(c.accent)).pin(Some(-4.), Some(18.), None, None))
                .child(diamond(Color::srgb(c.accent)).pin(None, Some(18.), Some(-4.), None)),
            // Amber diamond marker on the leading edge of the dark fill.
            ThemeId::Arcane => {
                row.child(diamond(Color::srgb(c.accent)).pin(Some(-3.), Some(18.), None, None))
            }
            // Neutral grey fill with a full-height orange stripe.
            ThemeId::Industrial => row.child(rail(4., Color::srgb(c.accent), 0., 0.)),
            // Layered offset-ink selection: soft coral edge plus rail.
            ThemeId::Risograph => row
                .border(1., Color::srgb(c.accent).alpha(0.65))
                .child(rail(3., Color::srgb(c.accent).alpha(0.85), 6., 6.)),
            // Faceted light edge over the blue fill, plus the rail.
            ThemeId::CutGlass => row
                .border(1., Color::srgb(c.accent).alpha(0.55))
                .child(rail(3., Color::srgb(c.accent), 8., 8.)),
            // Pale top edge over the blue fill; no rail.
            ThemeId::Miniatures => row.border(1., Color::srgb(c.accent).alpha(0.6)),
            // Midnight-blue fill with a faint constellation edge; no rail.
            ThemeId::Astral => row.border(1., Color::srgb(c.accent).alpha(0.35)),
            // Folded-plane fill: a short mint fold at the leading top corner.
            ThemeId::Origami => row.child(rail(4., Color::srgb(c.accent), 0., 26.)),
            // Rounded seal-brown fill with a thin coral outline; no rail.
            ThemeId::Mon => row.border(1., Color::srgb(c.accent).alpha(0.45)),
            _ => row.child(rail(3., Color::srgb(c.accent), 8., 8.)),
        }
    }

    /// On a backing tile (see selected_icon_backing) when selected.
    pub fn selected_icon(&self, icon: El, selected: bool, side: f32) -> El {
        if !selected {
            return icon;
        }
        match self.selected_icon_backing() {
            Some(bg) => el()
                .size(side, side)
                .radius(self.key_radius)
                .fill(Color::srgb(bg))
                .center()
                .child(icon),
            None => icon,
        }
    }

    /// A keyboard keycap in this theme's shape. Primary keycaps use the
    /// accent fill with on_accent text; others sit on the raised surface.
    pub fn keycap(&self, label: &str, primary: bool) -> El {
        let c = &self.colors;
        let (fg, border) = if primary {
            (c.on_accent, c.accent)
        } else {
            (c.text_strong, c.field_border)
        };
        let key = row()
            .h(22.)
            .px(7.)
            .center_y()
            .radius(self.key_radius)
            .border(1., Color::srgb(border));
        let key = if primary {
            key.fill(Color::srgb(c.accent))
        } else if self.id == ThemeId::Miniatures {
            gradient(key, VERTICAL, [0x5d5956, 0x3a3634])
        } else {
            key.fill(Color::srgb(c.surface))
        };
        key.child(
            text(label.to_owned())
                .font(type_::LABEL)
                .color(Color::srgb(fg)),
        )
    }
}
#[cfg(test)]
mod props;
#[cfg(test)]
pub(crate) use tests::{blend, contrast};
#[cfg(test)]
/// Colours actually painted on el: gradient stops in order, one flat
/// colour, or empty when the fill is transparent (parent shows through).
pub(crate) fn painted(el: &El) -> Vec<u32> {
    fn rgb(color: Color) -> u32 {
        u32::from_str_radix(&color.hex()[1..7], 16).expect("Color::hex is #rrggbbaa")
    }
    match el.vis.cold.radial.as_ref() {
        Some(gradient) => gradient.stops.iter().map(|&(_, c)| rgb(c)).collect(),
        None if el.vis.fill.a > 0.5 => vec![rgb(el.vis.fill)],
        None => Vec::new(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((rgb >> shift) & 0xff) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    pub(crate) fn contrast(a: u32, b: u32) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// `fg` painted at `alpha` over `bg` (the 8% white hover wash, the 10%
    /// attention sweep and the 15% badge fill are all blends of this shape).
    pub(crate) fn blend(fg: u32, bg: u32, alpha: f64) -> u32 {
        [16, 8, 0].iter().fold(0, |out, shift| {
            let f = f64::from((fg >> shift) & 0xff);
            let b = f64::from((bg >> shift) & 0xff);
            out | (((f * alpha + b * (1. - alpha)).round() as u32) << shift)
        })
    }

    fn check(theme: &Theme, what: &str, fg: u32, bg: u32, min: f64) {
        let ratio = contrast(fg, bg);
        assert!(
            ratio >= min,
            "{} {what}: {fg:06x} on {bg:06x} is {ratio:.2}:1, want >={min}",
            theme.slug
        );
    }

    /// Every theme's text stays readable (WCAG AA, 4.5:1) on the paint it is
    /// actually drawn on: window chrome, hover washes, fields and their
    /// selection, selected and popover rows, error surfaces, and rows under
    /// the attention sweep. Functional indicators (focus accent, error
    /// border, attention colours) aim for 3:1. The attention badge gets a
    /// renderer backing on strongly coloured selections, so its colour is
    /// only contracted on the plain row background.
    #[test]
    fn every_theme_text_meets_aa_on_its_paint() {
        for id in ThemeId::ALL {
            let theme = id.theme();
            let c = &theme.colors;
            for bg in [c.window, c.sidebar, c.header, c.surface, c.popover, c.field] {
                check(theme, "strong", c.text_strong, bg, 4.5);
                check(theme, "muted", c.text_muted, bg, 4.5);
            }
            // Hovered list rows and nav entries wash the background with white.
            for bg in [c.window, c.sidebar] {
                let hover = blend(0xffffff, bg, 0.08);
                check(theme, "strong on hover", c.text_strong, hover, 4.5);
                check(theme, "muted on hover", c.text_muted, hover, 4.5);
            }
            for bg in [c.window, c.surface, c.popover, c.field] {
                check(theme, "accent text", c.accent_text, bg, 4.5);
            }
            check(theme, "placeholder", c.placeholder, c.field, 4.5);
            check(theme, "on accent", c.on_accent, c.accent, 4.5);
            check(theme, "accent focus on field", c.accent, c.field, 3.);
            check(theme, "accent focus on window", c.accent, c.window, 3.);
            check(
                theme,
                "error on error surface",
                c.error,
                c.error_surface,
                4.5,
            );
            check(theme, "error on window", c.error, c.window, 4.5);
            check(theme, "error on surface", c.error, c.surface, 4.5);
            check(
                theme,
                "muted on error surface",
                c.text_muted,
                c.error_surface,
                4.5,
            );
            check(
                theme,
                "strong on error surface",
                c.text_strong,
                c.error_surface,
                4.5,
            );
            check(theme, "error border", c.error_border, c.surface, 3.);
            check(theme, "selected text", c.on_selection, c.selection, 4.5);
            check(theme, "selected muted", c.selected_muted, c.selection, 4.5);
            check(
                theme,
                "popover selected text",
                c.on_selection,
                c.popover_selection,
                4.5,
            );
            check(
                theme,
                "popover selected muted",
                c.selected_muted,
                c.popover_selection,
                4.5,
            );
            check(
                theme,
                "field text on text selection",
                c.text_strong,
                c.text_selection,
                4.5,
            );
            // A hovered selected row washes its fill with white too.
            let hover = blend(0xffffff, c.selection, 0.08);
            check(theme, "selected text on hover", c.on_selection, hover, 4.5);
            check(
                theme,
                "selected muted on hover",
                c.selected_muted,
                hover,
                4.5,
            );
            for attention in [
                c.attention_important,
                c.attention_time_sensitive,
                c.attention_critical,
            ] {
                check(theme, "attention on window", attention, c.window, 3.);
                let badge = blend(attention, c.window, 0.15);
                check(theme, "attention badge text", attention, badge, 4.5);
                let sweep = blend(attention, c.window, 0.10);
                check(theme, "strong over sweep", c.text_strong, sweep, 4.5);
                check(theme, "muted over sweep", c.text_muted, sweep, 4.5);
                let sel_sweep = blend(attention, c.selection, 0.10);
                check(
                    theme,
                    "selected text over sweep",
                    c.on_selection,
                    sel_sweep,
                    4.5,
                );
                check(
                    theme,
                    "selected muted over sweep",
                    c.selected_muted,
                    sel_sweep,
                    4.5,
                );
            }
        }
    }
}
