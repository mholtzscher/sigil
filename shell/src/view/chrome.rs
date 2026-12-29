//! Theme-specific header motifs drawn from the approved launcher studies.
//! Motifs are decorative shapes only: they carry no text, keys or handlers,
//! and the caller shows them only for an empty root query with spare width.

use crate::theme::{Theme, ThemeId};
use rune::{Color, El, Icon, el, row};

const FACETS: Icon = Icon {
    name: "header-facets",
    view: 36.,
    body: r#"<path d="M4 4h13l-6 12H4z" fill="currentColor" fill-opacity=".85"/><path d="M17 4h15v9H22z" fill="currentColor" fill-opacity=".5"/><path d="M22 13h10v19H11z" fill="currentColor" fill-opacity=".3"/><path d="M4 16h7l9 16H4z" fill="currentColor" fill-opacity=".55"/>"#,
};
const COMPASS: Icon = Icon {
    name: "header-compass",
    view: 36.,
    body: r#"<circle cx="18" cy="18" r="15" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M18 5l4 13-4-3-4 3z" fill="currentColor"/><path d="M18 31l-4-13 4 3 4-3z" fill="currentColor" fill-opacity=".6"/><circle cx="18" cy="18" r="2.4" fill="currentColor"/>"#,
};
const SEAL: Icon = Icon {
    name: "header-seal",
    view: 36.,
    body: r#"<circle cx="18" cy="18" r="14" fill="none" stroke="currentColor" stroke-width="1.8"/><circle cx="18" cy="18" r="8" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M18 8v5M18 23v5M8 18h5M23 18h5" stroke="currentColor" stroke-width="1.6"/><circle cx="18" cy="18" r="2.2" fill="currentColor"/>"#,
};
const CONSTELLATION: Icon = Icon {
    name: "header-constellation",
    view: 36.,
    body: r#"<path d="M5 27L13 15l7 6 6-12 5 4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-opacity=".65"/><circle cx="5" cy="27" r="2.2" fill="currentColor"/><circle cx="13" cy="15" r="2.8" fill="currentColor"/><circle cx="20" cy="21" r="1.8" fill="currentColor"/><circle cx="26" cy="9" r="2.4" fill="currentColor"/><circle cx="31" cy="13" r="1.6" fill="currentColor"/>"#,
};
const HALFTONE: Icon = Icon {
    name: "header-halftone",
    view: 36.,
    body: r#"<circle cx="6" cy="28" r="1.4" fill="currentColor"/><circle cx="13" cy="28" r="2" fill="currentColor"/><circle cx="20" cy="28" r="2.6" fill="currentColor"/><circle cx="27" cy="28" r="3.2" fill="currentColor"/><circle cx="33" cy="28" r="3.8" fill="currentColor"/><circle cx="9" cy="20" r="1.8" fill="currentColor" fill-opacity=".8"/><circle cx="17" cy="20" r="2.6" fill="currentColor" fill-opacity=".8"/><circle cx="25" cy="20" r="3.4" fill="currentColor" fill-opacity=".8"/><circle cx="32" cy="20" r="4" fill="currentColor" fill-opacity=".8"/><circle cx="13" cy="12" r="2.4" fill="currentColor" fill-opacity=".6"/><circle cx="22" cy="12" r="3.2" fill="currentColor" fill-opacity=".6"/><circle cx="30" cy="12" r="4" fill="currentColor" fill-opacity=".6"/><circle cx="19" cy="5" r="3" fill="currentColor" fill-opacity=".45"/><circle cx="28" cy="5" r="3.8" fill="currentColor" fill-opacity=".45"/>"#,
};
const ORIGAMI: Icon = Icon {
    name: "header-origami",
    view: 36.,
    body: r#"<path d="M3 33L18 3v30z" fill="currentColor" fill-opacity=".85"/><path d="M18 3l15 12-15 4z" fill="currentColor" fill-opacity=".5"/><path d="M18 19l15-4v18H18z" fill="currentColor" fill-opacity=".3"/>"#,
};
const SIGIL_MARK: Icon = Icon {
    name: "header-sigil",
    view: 36.,
    body: r#"<path d="M18 4l11 14-11 14L7 18z" fill="none" stroke="currentColor" stroke-width="1.8"/><circle cx="18" cy="18" r="4.5" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M18 4v8M18 24v8" stroke="currentColor" stroke-width="1.6"/>"#,
};

fn icon_motif(icon: &'static Icon, color: Color, size: f32) -> El {
    el().size(size, size)
        .center()
        .child(rune::icon(icon, size).color(color))
}

/// The approved header detail for a theme. Classic had no motif.
pub(super) fn motif(theme: &Theme) -> Option<El> {
    let c = &theme.colors;
    let accent = Color::srgb(c.accent);
    let wrap = |inner: El| row().key("query-motif").center_y().px(2.).child(inner);
    let bars = |alphas: [f32; 5]| {
        let mut stripes = row().gap(3.).center_y();
        for (i, a) in alphas.iter().enumerate() {
            stripes = stripes.child(el().w(3.).h(6. + i as f32 * 2.).fill(accent.alpha(*a)));
        }
        stripes
    };
    Some(match theme.id {
        ThemeId::Classic => return None,
        ThemeId::CutGlass => wrap(icon_motif(&FACETS, accent, 32.)),
        ThemeId::Sigils => wrap(icon_motif(&SIGIL_MARK, accent, 30.)),
        ThemeId::Miniatures => wrap(
            row()
                .gap(4.)
                .center_y()
                .child(el().size(9., 9.).radius(3.).fill(accent.alpha(0.55)))
                .child(
                    el().size(14., 14.)
                        .radius(4.)
                        .fill(accent.alpha(0.9))
                        .border(1., Color::srgb(c.field_border)),
                )
                .child(el().size(9., 9.).radius(3.).fill(accent.alpha(0.7))),
        ),
        ThemeId::Graphite => wrap(
            rune::col()
                .gap(3.)
                .child(el().w(24.).h(2.).fill(accent.alpha(0.9)))
                .child(el().w(18.).h(2.).fill(Color::srgb(c.text_muted).alpha(0.8)))
                .child(
                    el().w(12.)
                        .h(2.)
                        .fill(Color::srgb(c.text_muted).alpha(0.55)),
                ),
        ),
        ThemeId::Occult => wrap(icon_motif(&COMPASS, accent, 30.)),
        ThemeId::Industrial => wrap(bars([0.95, 0.8, 0.65, 0.5, 0.35])),
        ThemeId::Risograph => wrap(icon_motif(&HALFTONE, accent, 32.)),
        ThemeId::Swiss => wrap(
            row()
                .gap(5.)
                .center_y()
                .child(el().size(12., 12.).fill(accent))
                .child(el().w(16.).h(3.).fill(accent.alpha(0.8)))
                .child(el().w(8.).h(3.).fill(Color::srgb(c.text_muted))),
        ),
        ThemeId::Mon => wrap(icon_motif(&SEAL, accent, 28.)),
        ThemeId::Astral => wrap(icon_motif(&CONSTELLATION, accent, 34.)),
        ThemeId::Origami => wrap(icon_motif(&ORIGAMI, accent, 30.)),
        ThemeId::Arcane => wrap(
            row()
                .gap(6.)
                .center_y()
                .child(el().w(18.).h(1.).fill(accent.alpha(0.55)))
                .child(el().size(7., 7.).radius(1.).fill(accent))
                .child(el().size(3., 3.).radius(1.5).fill(accent.alpha(0.7))),
        ),
    })
}
