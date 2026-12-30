//! Build-time celebration shaders: prepends the shared prelude below to the
//! project-owned WGSL bodies in `shell/src/celebration/` and translates each
//! to MSL with the pinned, MSL-only `rune-wgsl` crate (build-time only; the
//! translator is never linked into the app). Emits, for each of the eight
//! effect ids, `<root>/celebration/<id>.wgsl` (the adapted WGSL module,
//! used on Linux) and `<root>/celebration/<id>.metal` (MSL, used on macOS),
//! on every host so cross builds work.

use std::fs;
use std::path::Path;

use rune_wgsl::{compile_to_msl, MslOptions, WgslStage};

/// Effect id -> WGSL body files, in the exact concatenation order the
/// Rune shell uses (`celebration.rs::source`); `rage` composites four
/// layer bodies under its main body.
const EFFECTS: [(&str, &[&str]); 8] = [
    ("confetti", &["confetti"]),
    ("fireworks", &["fireworks"]),
    ("snow", &["snow"]),
    ("spell", &["spell"]),
    ("fire", &["fire"]),
    ("blood", &["blood"]),
    ("wasted", &["wasted"]),
    (
        "rage",
        &[
            "rage_printer",
            "rage_paper",
            "rage_stapler",
            "rage_debris",
            "rage",
        ],
    ),
];

/// Shared prelude prepended to every body. The uniform block is exactly
/// 32 bytes at the single binding 0; the vertex shader emits a full-screen
/// oversize triangle whose UV origin is top-left (y flipped). Bodies read
/// elapsed seconds via `rune_param(0u)` and return colour via
/// `rune_from_srgb`, which clamps to straight-alpha sRGB for an
/// RGBA8Unorm upload target.
const PRELUDE: &str = r##"
// Shared celebration prelude: 32-byte uniforms, single binding 0.
struct RuneShaderUniforms {
    pixel_size: vec2<f32>,
    layer_offset: vec2<f32>,
    layer_size: vec2<f32>,
    elapsed: f32,
    pad: f32,
};

struct RuneShaderIn {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u_rune: RuneShaderUniforms;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> RuneShaderIn {
    var p = vec2<f32>(-1.0, -1.0);
    if (vi == 1u) {
        p = vec2<f32>(3.0, -1.0);
    } else if (vi == 2u) {
        p = vec2<f32>(-1.0, 3.0);
    }
    var out: RuneShaderIn;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

fn rune_param(index: u32) -> f32 {
    return u_rune.elapsed;
}

fn rune_from_srgb(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(c.a, 0.0, 1.0));
}

"##;

/// Writes `<root>/celebration/<id>.wgsl` and `<id>.metal` for every
/// effect in `EFFECTS`, translated from the exact project WGSL bodies.
/// Returns the number of effects written (8). Fails on any unreadable
/// body, translation error, unexpected entry point, or unexpected Metal
/// buffer slot, so a divergent shader can never be staged silently.
pub fn write(root: &Path) -> Result<usize, String> {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shell/src/celebration");
    let out_dir = root.join("celebration");
    fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;

    let mut written = 0usize;
    for (id, files) in EFFECTS {
        let mut module = String::from(PRELUDE);
        for file in files {
            let path = src_dir.join(format!("{file}.wgsl"));
            let body = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            module.push_str(&body);
            module.push('\n');
        }

        let msl = compile_to_msl(&module, &MslOptions::default())
            .map_err(|e| format!("{id}: WGSL to MSL translation failed: {e}"))?;
        check_entries(id, &msl.entry_points)?;
        check_buffer_slot(id, &msl.source)?;

        let wgsl_out = out_dir.join(format!("{id}.wgsl"));
        fs::write(&wgsl_out, &module).map_err(|e| format!("{}: {e}", wgsl_out.display()))?;
        let metal_out = out_dir.join(format!("{id}.metal"));
        fs::write(&metal_out, &msl.source).map_err(|e| format!("{}: {e}", metal_out.display()))?;
        written += 1;
    }
    Ok(written)
}

/// Requires exactly one emitted vertex entry (`vs_main`) and one fragment
/// entry (`fs_main`), matched on the translator's actual entry-point names.
fn check_entries(id: &str, entry_points: &[(String, WgslStage, [u32; 3])]) -> Result<(), String> {
    let vertex: Vec<&str> = entry_points
        .iter()
        .filter(|(_, stage, _)| *stage == WgslStage::Vertex)
        .map(|(name, _, _)| name.as_str())
        .collect();
    let fragment: Vec<&str> = entry_points
        .iter()
        .filter(|(_, stage, _)| *stage == WgslStage::Fragment)
        .map(|(name, _, _)| name.as_str())
        .collect();
    if vertex != ["vs_main"] {
        return Err(format!(
            "{id}: expected exactly one vs_main vertex entry, got {vertex:?}"
        ));
    }
    if fragment != ["fs_main"] {
        return Err(format!(
            "{id}: expected exactly one fs_main fragment entry, got {fragment:?}"
        ));
    }
    Ok(())
}

/// Requires the single uniform binding to land at `[[buffer(0)]]` and no
/// other buffer slot to be emitted.
fn check_buffer_slot(id: &str, source: &str) -> Result<(), String> {
    if !source.contains("[[buffer(0)]]") {
        return Err(format!("{id}: uniform is not at [[buffer(0)]]"));
    }
    for slot in 1..16u32 {
        if source.contains(&format!("[[buffer({slot})]]")) {
            return Err(format!("{id}: unexpected [[buffer({slot})]] in MSL"));
        }
    }
    Ok(())
}
