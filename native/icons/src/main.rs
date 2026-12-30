// Build-time rasterizer: renders every bundled symbol SVG to a tightly
// packed straight-alpha sRGB RGBA8 file. Study sets are 56x56; Classic
// glyphs are 36x36 with no tile background (the shell paints tile colours).
// Meeting provider logos are 46x46 (2x the 23pt display size). It also
// emits the celebration shaders (see celebration.rs).
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Resolvers, Tree};

mod celebration;
mod emoji;

const SETS: [&str; 13] = [
    "arcane",
    "astral",
    "classic",
    "cut-glass",
    "graphite",
    "industrial",
    "miniatures",
    "mon",
    "occult",
    "origami",
    "risograph",
    "sigils",
    "swiss",
];

/// Classic sources, mirroring `classic()` in `shell/src/symbols.rs`:
/// the 20 Lucide glyphs plus the 4 bespoke Classic marks.
const CLASSIC: [(&str, &str); 24] = [
    ("app", "lucide/app-window"),
    ("update", "lucide/refresh-cw"),
    ("clipboard", "lucide/clipboard"),
    ("clipboard-off", "lucide/clipboard-x"),
    ("emoji", "lucide/face-slightly-smiling"),
    ("uuid", "lucide/hash"),
    ("process", "lucide/cpu"),
    ("link", "lucide/link"),
    ("link-plus", "lucide/bookmark-plus"),
    ("terminal", "lucide/square-terminal"),
    ("gif", "lucide/film"),
    ("repo", "lucide/folder-git-2"),
    ("pull-request", "lucide/git-pull-request"),
    ("streamer", "lucide/video"),
    ("private", "lucide/eye-off"),
    ("settings", "lucide/settings"),
    ("trash", "lucide/trash"),
    ("warning", "lucide/triangle-exclamation-point"),
    ("key", "lucide/key-round"),
    ("cloud", "lucide/cloud"),
    ("calendar", "themes/classic/calendar"),
    ("devtools", "themes/classic/devtools"),
    ("hotkeys", "themes/classic/hotkeys"),
    ("appearance", "themes/classic/appearance"),
];

/// Meeting provider logos in shell/assets/meeting/, rendered at 46x46
/// (2x the 23pt display size) into <output-root>/meeting/. Sources are
/// Iconify Logos 1.2.4 (CC0 1.0); the licence text lives at
/// shell/assets/meeting/LICENSE and must be carried by the later
/// packaging stage — this rasterizer only emits the .rgba files.
const MEETING: [&str; 4] = ["meet", "slack", "teams", "zoom"];
const MEETING_SIZE: u32 = 46;

fn main() -> ExitCode {
    match run() {
        Ok((theme, meeting, emoji_rows, emoji_variants, celebrations)) => {
            println!(
                "wrote {} RGBA files ({theme} theme, {meeting} meeting), emoji.json ({emoji_rows} emoji, {emoji_variants} variants) and {celebrations} celebration shaders",
                theme + meeting
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("sigil-icons: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(usize, usize, usize, usize, usize), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [root] = args.as_slice() else {
        return Err("usage: sigil-icons <output-root>".to_string());
    };
    let root = PathBuf::from(root);
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shell/assets");

    let names = svg_stems(&assets.join("themes/arcane"))?;
    if names.len() != 24 {
        return Err(format!(
            "arcane set has {} symbols, expected 24",
            names.len()
        ));
    }
    let classic_names: BTreeSet<&str> = CLASSIC.iter().map(|(name, _)| *name).collect();
    if classic_names.len() != 24 || !classic_names.iter().all(|n| names.contains(*n)) {
        return Err("Classic mapping does not cover the canonical symbols".to_string());
    }
    let meeting_stems = svg_stems(&assets.join("meeting"))?;
    let expected_meeting: BTreeSet<String> = MEETING.iter().map(|n| n.to_string()).collect();
    if meeting_stems != expected_meeting {
        return Err(format!(
            "meeting set has {meeting_stems:?}, expected [meet, slack, teams, zoom]"
        ));
    }

    let mut written = 0usize;
    for set in SETS {
        let size: u32 = if set == "classic" { 36 } else { 56 };
        if set != "classic" {
            let stems = svg_stems(&assets.join("themes").join(set))?;
            if stems != names {
                return Err(format!(
                    "set {set} does not contain exactly the canonical symbols"
                ));
            }
        }
        for name in &names {
            let src = if set == "classic" {
                let rel = CLASSIC
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, rel)| *rel)
                    .ok_or_else(|| format!("no Classic source for {name}"))?;
                assets.join(format!("{rel}.svg"))
            } else {
                assets.join("themes").join(set).join(format!("{name}.svg"))
            };
            let rgba = render(&src, size)?;
            let out = root.join(set).join(format!("{name}.rgba"));
            fs::create_dir_all(out.parent().unwrap_or(&root))
                .map_err(|e| format!("{}: {e}", out.display()))?;
            fs::write(&out, rgba).map_err(|e| format!("{}: {e}", out.display()))?;
            written += 1;
        }
    }

    let mut meeting_written = 0usize;
    for name in MEETING {
        let src = assets.join("meeting").join(format!("{name}.svg"));
        let rgba = render(&src, MEETING_SIZE)?;
        let out = root.join("meeting").join(format!("{name}.rgba"));
        fs::create_dir_all(out.parent().unwrap_or(&root))
            .map_err(|e| format!("{}: {e}", out.display()))?;
        fs::write(&out, rgba).map_err(|e| format!("{}: {e}", out.display()))?;
        meeting_written += 1;
    }

    let (emoji_rows, emoji_variants) = emoji::write(&root)?;
    let celebrations = celebration::write(&root)?;
    Ok((
        written,
        meeting_written,
        emoji_rows,
        emoji_variants,
        celebrations,
    ))
}

fn svg_stems(dir: &Path) -> Result<BTreeSet<String>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut stems = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        if path.extension().map(|x| x == "svg").unwrap_or(false) {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| format!("{}: non-UTF8 file name", path.display()))?;
            stems.insert(stem.to_string());
        }
    }
    Ok(stems)
}

/// Renders `src` centred on a transparent `size`x`size` square and returns
/// straight-alpha RGBA8 texels. Errors on missing, invalid, or blank art.
fn render(src: &Path, size: u32) -> Result<Vec<u8>, String> {
    let data = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let tree = Tree::from_data(&data, &Options::default(), &Resolvers::default())
        .map_err(|e| format!("{}: invalid SVG: {e}", src.display()))?;
    let svg: resvg::usvg::Size = tree.size();
    let (w, h) = (svg.width(), svg.height());
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Err(format!("{}: invalid SVG size", src.display()));
    }
    let scale = (size as f32 / w).min(size as f32 / h);
    let tf = Transform::from_translate(
        (size as f32 - w * scale) / 2.0,
        (size as f32 - h * scale) / 2.0,
    )
    .pre_concat(Transform::from_scale(scale, scale));
    let mut pixmap = Pixmap::new(size, size)
        .ok_or_else(|| format!("{}: canvas allocation failed", src.display()))?;
    resvg::render(&tree, tf, &mut pixmap.as_mut());

    // Pixmap stores premultiplied RGBA; demultiply to straight alpha.
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let mut visible = 0usize;
    for px in pixmap.data().as_chunks::<4>().0 {
        let a = px[3] as u32;
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        visible += 1;
        for c in &px[..3] {
            out.push((((*c as u32) * 255 + a / 2) / a).min(255) as u8);
        }
        out.push(px[3]);
    }
    if visible == 0 {
        return Err(format!("{}: blank", src.display()));
    }
    Ok(out)
}
