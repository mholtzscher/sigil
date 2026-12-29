use crate::theme::ThemeId;
use rune::{Color, El, Image, ImageCache, SurfaceFit, el};
use std::{cell::RefCell, collections::HashMap};

#[cfg(test)]
mod props;

/// The 24 built-in symbol names: the original 20 plus the four separated
/// meanings (calendar, devtools, hotkeys, appearance). Every set
/// resolves each of these; anything else is unknown and falls back.
/// This one list drives NAMES and every non-Classic include below, so
/// compile-time include_bytes! still guarantees each bundled mark exists.
macro_rules! mark {
    ($slug:literal, $input:expr, $($file:literal),*) => {
        match $input {
            $(
                $file => Some(Artwork::Mark(include_bytes!(concat!(
                    "../assets/themes/", $slug, "/", $file, ".svg"
                )))),
            )*
            _ => None,
        }
    };
}

macro_rules! define_artwork {
    ($($name:literal),+ $(,)?) => {
        pub(crate) const NAMES: &[&str] = &[$($name),+];

        fn artwork(set: ThemeId, name: &str) -> Option<Artwork> {
            match set {
                ThemeId::Classic => classic(name),
                ThemeId::CutGlass => mark!("cut-glass", name, $($name),*),
                ThemeId::Sigils => mark!("sigils", name, $($name),*),
                ThemeId::Miniatures => mark!("miniatures", name, $($name),*),
                ThemeId::Graphite => mark!("graphite", name, $($name),*),
                ThemeId::Occult => mark!("occult", name, $($name),*),
                ThemeId::Industrial => mark!("industrial", name, $($name),*),
                ThemeId::Risograph => mark!("risograph", name, $($name),*),
                ThemeId::Swiss => mark!("swiss", name, $($name),*),
                ThemeId::Mon => mark!("mon", name, $($name),*),
                ThemeId::Astral => mark!("astral", name, $($name),*),
                ThemeId::Origami => mark!("origami", name, $($name),*),
                ThemeId::Arcane => mark!("arcane", name, $($name),*),
            }
        }
    };
}
define_artwork!(
    "app",
    "update",
    "clipboard",
    "clipboard-off",
    "emoji",
    "uuid",
    "process",
    "link",
    "link-plus",
    "terminal",
    "gif",
    "repo",
    "pull-request",
    "streamer",
    "private",
    "settings",
    "trash",
    "warning",
    "key",
    "cloud",
    "calendar",
    "devtools",
    "hotkeys",
    "appearance",
);
#[derive(Default)]
pub(crate) struct Symbols(RefCell<HashMap<(ThemeId, &'static str, u32), Image>>);

enum Artwork {
    /// Classic: white glyph on a coloured 28pt tile.
    Tile { svg: &'static [u8], background: u32 },
    /// Other sets: transparent mark fitted into the 28pt slot.
    Mark(&'static [u8]),
}

fn classic(name: &str) -> Option<Artwork> {
    macro_rules! glyph {
        ($file:literal, $color:literal) => {
            Some(Artwork::Tile {
                svg: include_bytes!(concat!("../assets/lucide/", $file)).as_slice(),
                background: $color,
            })
        };
    }
    macro_rules! themed {
        ($name:literal, $color:literal) => {
            Some(Artwork::Tile {
                svg: include_bytes!(concat!("../assets/themes/classic/", $name, ".svg")).as_slice(),
                background: $color,
            })
        };
    }
    match name {
        "app" => glyph!("app-window.svg", 0x466ba3),
        "update" => glyph!("refresh-cw.svg", 0x37866c),
        "clipboard" => glyph!("clipboard.svg", 0x367f79),
        "clipboard-off" => glyph!("clipboard-x.svg", 0x59657e),
        "emoji" => glyph!("face-slightly-smiling.svg", 0xb37a36),
        "uuid" => glyph!("hash.svg", 0x7262a4),
        "process" => glyph!("cpu.svg", 0x387e92),
        "link" => glyph!("link.svg", 0x4276a3),
        "link-plus" => glyph!("bookmark-plus.svg", 0x37866c),
        "terminal" => glyph!("square-terminal.svg", 0x51637a),
        "gif" => glyph!("film.svg", 0x985781),
        "repo" => glyph!("folder-git-2.svg", 0x4a6fa5),
        "pull-request" => glyph!("git-pull-request.svg", 0x37866c),
        "streamer" => glyph!("video.svg", 0x895ba2),
        "private" => glyph!("eye-off.svg", 0x444c60),
        "settings" => glyph!("settings.svg", 0x636d80),
        "trash" => glyph!("trash.svg", 0xa05155),
        "warning" => glyph!("triangle-exclamation-point.svg", 0xb05e39),
        "key" => glyph!("key-round.svg", 0x927337),
        "cloud" => glyph!("cloud.svg", 0xb86b2a),
        "calendar" => themed!("calendar", 0x3d6e91),
        "devtools" => themed!("devtools", 0x51637a),
        "hotkeys" => themed!("hotkeys", 0x8c6140),
        "appearance" => themed!("appearance", 0x7a4a63),
        _ => None,
    }
}

fn chevron_svg(theme: ThemeId) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"#{:06x}\" stroke-width=\"2.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"m6 9 6 6 6-6\"/></svg>",
        theme.theme().colors.text_muted
    )
}

impl Symbols {
    /// UI chevron follows the window theme (not the icon-set override),
    /// tinted with that theme's muted-text colour.
    pub fn chevron(&self, cache: &ImageCache, theme: ThemeId, fixture: bool) -> Option<El> {
        let svg = chevron_svg(theme);
        let mut images = self.0.borrow_mut();
        let image = images
            .entry((theme, "chevron-down", 14))
            .or_insert_with(|| cache.svg(svg.as_bytes(), 14., 2.));
        if fixture {
            image.wait().ok()?;
        }
        if image.error().is_some() {
            return None;
        }
        Some(
            el().size(14., 14.)
                .pixels_fit(image.pixels(), SurfaceFit::Fit),
        )
    }

    pub fn tile(
        &self,
        cache: &ImageCache,
        set: ThemeId,
        name: &'static str,
        fixture: bool,
    ) -> Option<El> {
        let (svg, raster, background) = match artwork(set, name)? {
            Artwork::Tile { svg, background } => (svg, 18., Some(background)),
            Artwork::Mark(svg) => (svg, 28., None),
        };
        let mut images = self.0.borrow_mut();
        let image = images
            .entry((set, name, raster as u32))
            .or_insert_with(|| cache.svg(svg, raster, 2.));
        if fixture {
            image.wait().ok()?;
        }
        if image.error().is_some() {
            return None;
        }
        let glyph = el()
            .size(raster, raster)
            .pixels_fit(image.pixels(), SurfaceFit::Fit);
        Some(match background {
            Some(color) => el()
                .size(28., 28.)
                .radius(8.)
                .fill(Color::srgb(color))
                .center()
                .child(glyph),
            None => el().size(28., 28.).child(glyph),
        })
    }
}
