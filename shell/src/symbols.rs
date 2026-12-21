use rune::{Color, El, Image, ImageCache, SurfaceFit, el};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};

pub(crate) struct SourceApp {
    pub path: Option<PathBuf>,
    pub name: String,
}

impl SourceApp {
    pub fn short_name(&self) -> &str {
        match self.name.as_str() {
            "Google Chrome" => "Chrome",
            "Visual Studio Code" => "VS Code",
            name => name,
        }
    }
}

#[derive(Default)]
pub(crate) struct Symbols {
    images: RefCell<HashMap<(&'static str, u32), Image>>,
    apps: RefCell<HashMap<String, Rc<SourceApp>>>,
}

impl Symbols {
    pub fn source_app(&self, bundle: &str, fixture: bool) -> Rc<SourceApp> {
        let mut apps = self.apps.borrow_mut();
        if let Some(app) = apps.get(bundle) {
            return app.clone();
        }
        let path = if fixture {
            None
        } else {
            crate::os::application_path(bundle)
        };
        let name = path
            .as_deref()
            .and_then(|p| p.file_stem())
            .and_then(|n| n.to_str())
            .unwrap_or_else(|| match bundle {
                "com.google.Chrome" => "Google Chrome",
                "com.apple.finder" => "Finder",
                "com.apple.screencaptureui" | "com.apple.screencapture" => "Screenshot",
                _ => bundle
                    .rsplit('.')
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Unknown"),
            })
            .to_owned();
        let app = Rc::new(SourceApp { path, name });
        apps.insert(bundle.to_owned(), app.clone());
        app
    }

    pub fn chevron(&self, cache: &ImageCache, fixture: bool) -> Option<El> {
        const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#a1a1aa" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"##;
        let mut images = self.images.borrow_mut();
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
        macro_rules! outline {
            ($path:literal, $color:literal) => {
                (concat!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d=""##,
                    $path,
                    r#""/></svg>"#
                ).as_bytes(), $color)
            };
        }
        let (svg, color) = match name {
            "image" => outline!("M3 3h18v18H3zM3 17l5-5 4 4 5-6 4 5M8 8h1", 0x437baa),
            "screenshot" => outline!("M3 8V3h5m8 0h5v5m0 8v5h-5m-8 0H3v-5M7 9h10v7H7z", 0x626c83),
            "files" => outline!("M2 5h8l2 3h10v12H2z", 0x5372af),
            "code" => outline!("M7 7l-5 5 5 5m10-10 5 5-5 5M14 4l-4 16", 0x386995),
            "json" => outline!("M9 3H6v7l-3 2 3 2v7h3M15 3h3v7l3 2-3 2v7h-3", 0x8760a7),
            "text" => outline!("M4 5h16M4 10h12M4 15h16M4 20h8", 0x367f79),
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
        let mut images = self.images.borrow_mut();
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
