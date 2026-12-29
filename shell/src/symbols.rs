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
                svg: include_bytes!(concat!("../assets/", $file, ".svg")).as_slice(),
                background: $color,
            })
        };
    }

    match name {
        "app" => glyph!("lucide/app-window", 0x466ba3),
        "update" => glyph!("lucide/refresh-cw", 0x37866c),
        "clipboard" => glyph!("lucide/clipboard", 0x367f79),
        "clipboard-off" => glyph!("lucide/clipboard-x", 0x59657e),
        "emoji" => glyph!("lucide/face-slightly-smiling", 0xb37a36),
        "uuid" => glyph!("lucide/hash", 0x7262a4),
        "process" => glyph!("lucide/cpu", 0x387e92),
        "link" => glyph!("lucide/link", 0x4276a3),
        "link-plus" => glyph!("lucide/bookmark-plus", 0x37866c),
        "terminal" => glyph!("lucide/square-terminal", 0x51637a),
        "gif" => glyph!("lucide/film", 0x985781),
        "repo" => glyph!("lucide/folder-git-2", 0x4a6fa5),
        "pull-request" => glyph!("lucide/git-pull-request", 0x37866c),
        "streamer" => glyph!("lucide/video", 0x895ba2),
        "private" => glyph!("lucide/eye-off", 0x444c60),
        "settings" => glyph!("lucide/settings", 0x636d80),
        "trash" => glyph!("lucide/trash", 0xa05155),
        "warning" => glyph!("lucide/triangle-exclamation-point", 0xb05e39),
        "key" => glyph!("lucide/key-round", 0x927337),
        "cloud" => glyph!("lucide/cloud", 0xb86b2a),
        "calendar" => glyph!("themes/classic/calendar", 0x3d6e91),
        "devtools" => glyph!("themes/classic/devtools", 0x51637a),
        "hotkeys" => glyph!("themes/classic/hotkeys", 0x8c6140),
        "appearance" => glyph!("themes/classic/appearance", 0x7a4a63),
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
    fn cached_glyph(
        &self,
        key: (ThemeId, &'static str, u32),
        fixture: bool,
        load: impl FnOnce(f32) -> Image,
    ) -> Option<El> {
        let size = key.2 as f32;
        let mut images = self.0.borrow_mut();
        let image = images.entry(key).or_insert_with(|| load(size));
        if fixture {
            image.wait().ok()?;
        }
        if image.error().is_some() {
            return None;
        }
        Some(
            el().size(size, size)
                .pixels_fit(image.pixels(), SurfaceFit::Fit),
        )
    }

    /// UI chevron follows the window theme (not the icon-set override),
    /// tinted with that theme's muted-text colour.
    pub fn chevron(&self, cache: &ImageCache, theme: ThemeId, fixture: bool) -> Option<El> {
        self.cached_glyph((theme, "chevron-down", 14), fixture, |size| {
            cache.svg(chevron_svg(theme).as_bytes(), size, 2.)
        })
    }

    pub fn tile(
        &self,
        cache: &ImageCache,
        set: ThemeId,
        name: &'static str,
        fixture: bool,
    ) -> Option<El> {
        let (svg, raster, background) = match artwork(set, name)? {
            Artwork::Tile { svg, background } => (svg, 18, Some(background)),
            Artwork::Mark(svg) => (svg, 28, None),
        };
        let glyph = self.cached_glyph((set, name, raster), fixture, |size| {
            cache.svg(svg, size, 2.)
        })?;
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
