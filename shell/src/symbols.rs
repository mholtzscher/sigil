use rune::{Color, El, Image, ImageCache, SurfaceFit, el};
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
pub(crate) struct Symbols(RefCell<HashMap<(&'static str, u32), Image>>);

impl Symbols {
    pub fn chevron(&self, cache: &ImageCache, fixture: bool) -> Option<El> {
        const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#a1a1aa" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"##;
        let mut images = self.0.borrow_mut();
        let image = images
            .entry(("chevron-down", 14))
            .or_insert_with(|| cache.svg(SVG, 14., 2.));
        if fixture {
            image.wait().ok()?;
        }
        Some(
            el().size(14., 14.)
                .pixels_fit(image.pixels(), SurfaceFit::Fit),
        )
    }

    pub fn tile(&self, cache: &ImageCache, name: &'static str, fixture: bool) -> Option<El> {
        macro_rules! glyph {
            ($name:literal,$color:literal) => {
                (
                    include_bytes!(concat!("../assets/lucide/", $name, ".svg")).as_slice(),
                    $color,
                )
            };
        }
        let (svg, color) = match name {
            "app" => glyph!("app-window", 0x466ba3),
            "update" => glyph!("refresh-cw", 0x37866c),
            "clipboard" => glyph!("clipboard", 0x367f79),
            "clipboard-off" => glyph!("clipboard-x", 0x59657e),
            "emoji" => glyph!("face-slightly-smiling", 0xb37a36),
            "uuid" => glyph!("hash", 0x7262a4),
            "process" => glyph!("cpu", 0x387e92),
            "link" => glyph!("link", 0x4276a3),
            "link-plus" => glyph!("bookmark-plus", 0x37866c),
            "terminal" => glyph!("square-terminal", 0x51637a),
            "gif" => glyph!("film", 0x985781),
            "repo" => glyph!("folder-git-2", 0x4a6fa5),
            "pull-request" => glyph!("git-pull-request", 0x37866c),
            "streamer" => glyph!("video", 0x895ba2),
            "private" => glyph!("eye-off", 0x444c60),
            "settings" => glyph!("settings", 0x636d80),
            "trash" => glyph!("trash", 0xa05155),
            "warning" => glyph!("triangle-exclamation-point", 0xb05e39),
            "key" => glyph!("key-round", 0x927337),
            "cloud" => glyph!("cloud", 0xb86b2a),
            _ => return None,
        };
        let mut images = self.0.borrow_mut();
        let image = images
            .entry((name, 18))
            .or_insert_with(|| cache.svg(svg, 18., 2.));
        if fixture {
            image.wait().ok()?;
        }
        Some(
            el().size(28., 28.)
                .radius(8.)
                .fill(Color::srgb(color))
                .center()
                .child(
                    el().size(18., 18.)
                        .pixels_fit(image.pixels(), SurfaceFit::Fit),
                ),
        )
    }
}
