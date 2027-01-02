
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

// Six seconds of snow. Coordinates are in screen heights, y down.
fn snow_random(cell: vec2<f32>, seed: f32) -> vec3<f32> {
    let p = fract(vec3<f32>(cell.x, cell.y, seed) * vec3<f32>(0.1031, 0.1030, 0.0973));
    let q = p + vec3<f32>(dot(p, p.yzx + vec3<f32>(33.33)));
    return fract((q.xxy + q.yzz) * q.zyx);
}

fn snow_layer(
    pos: vec2<f32>,
    t: f32,
    cells: f32,
    speed: f32,
    seed: f32,
    size: f32,
    blur: f32,
) -> f32 {
    // Move the coordinate system with the gust before indexing cells.
    // Flakes retain their identities as they drift across the screen.
    let wind = 0.17 * t + 0.27 * sin(1.24 * t - pos.y * 3.2 + speed * 4.0);
    let y = (pos.y - speed * t) * cells + seed;
    let row = floor(y);
    let x = (pos.x - speed * wind) * cells + row * 0.618 + seed;
    let id = vec2<f32>(floor(x), row);
    let r = snow_random(id, seed);
    if r.z < 0.17 {
        return 0.0;
    }

    // Reserve room for the full drift and soft edge inside each cell.
    let delta = fract(vec2<f32>(x, y)) - (vec2<f32>(0.25) + r.xy * 0.50);
    if max(abs(delta.x), abs(delta.y)) > 0.25 {
        return 0.0;
    }
    let grain = snow_random(id.yx, seed + 8.21);
    let phase = grain.x * 6.283185 + t * (0.96 + grain.y * 1.13);
    let drift = vec2<f32>(0.08 * sin(phase), 0.045 * cos(phase * 1.34));
    let radius = size * (0.55 + 0.65 * grain.z);
    let d = (delta - drift) / radius;
    if dot(d, d) > 3.61 {
        return 0.0;
    }

    // Project a tumbling aggregate. Defocus merges the individual ice
    // grains into a soft patch of scattered light near the camera.
    let spin = r.x * 6.283185 + t * (grain.y - 0.5) * 2.6 + 0.38 * sin(phase);
    let c = cos(spin);
    let s = sin(spin);
    let face = abs(cos(phase * 0.83 + r.y * 4.0));
    let q = vec2<f32>(d.x * c - d.y * s, (d.x * s + d.y * c) / (0.51 + 0.49 * face));
    let core = length(q) - 0.63;
    let tip = length(q - vec2<f32>(0.61, grain.y - 0.5)) - (0.23 + 0.22 * r.z);
    let tail = length(q + vec2<f32>(0.56, r.x - 0.5)) - (0.24 + 0.21 * grain.x);
    let bud = length(q - vec2<f32>(r.y - 0.5, 0.55)) - 0.32;
    let cluster = min(min(core, tip), min(tail, bud));
    let softness = clamp(blur + 0.22 * (grain.x - 0.5), 0.0, 1.0);
    // Fold into a sixty-degree sector around the closest crystal arm.
    let a = abs(q);
    let arm = max(a.x, dot(a, vec2<f32>(0.5, 0.8660254)));
    let side = min(a.y, abs(0.8660254 * a.x - 0.5 * a.y));
    let stem = max(side - 0.105, arm - 1.07);
    let twig = max(abs(arm - 0.43 - side * 0.73) - 0.093, side - 0.30);
    let crystal = min(min(stem, twig), length(q) - 0.31);
    let resolved = smoothstep(0.48, 0.84, grain.z) * (1.0 - smoothstep(0.24, 0.48, blur));
    let edge = mix(mix(cluster, crystal, resolved), length(d) - 0.71, softness);
    let width = 0.19 + 0.89 * softness - 0.10 * resolved;
    let coverage = 1.0 - smoothstep(-width, width, edge);
    let glint = smoothstep(0.93, 1.0, sin(phase * 1.73 + spin));
    let light = 0.51 + 0.25 * r.z + 0.22 * face + 0.32 * glint;
    return coverage * min(light, 1.0);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = rune_param(0u);
    let uv = (in.uv * u_rune.pixel_size - u_rune.layer_offset)
        / max(u_rune.layer_size, vec2<f32>(1.0));
    let aspect = u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0);
    let pa = vec2<f32>(uv.x * aspect, uv.y);

    let far_flakes = snow_layer(pa, t, 13.7, 0.051, 3.1, 0.041, 0.53) * 0.65;
    let back = snow_layer(pa, t, 10.4, 0.077, 7.7, 0.048, 0.27) * 0.85;
    let mid = snow_layer(pa, t, 8.3, 0.105, 13.9, 0.056, 0.07);
    let front = snow_layer(pa, t, 5.9, 0.147, 23.3, 0.064, 0.24) * 0.96;
    let near_flakes = snow_layer(pa, t, 3.6, 0.208, 41.5, 0.071, 0.95) * 0.48;

    let acc = 1.0 - (1.0 - far_flakes) * (1.0 - back) * (1.0 - mid)
        * (1.0 - front) * (1.0 - near_flakes);
    let sumw = far_flakes + back + mid + front + near_flakes;
    let colsum = vec3<f32>(0.84, 0.91, 1.0) * far_flakes
        + vec3<f32>(0.91, 0.96, 1.0) * (back + near_flakes)
        + vec3<f32>(0.98, 0.99, 1.0) * (mid + front);

    let fade = smoothstep(0.0, 0.9, t) * (1.0 - smoothstep(5.0, 6.0, t));
    let alpha = clamp(acc, 0.0, 1.0) * fade;
    if alpha <= 0.0 || sumw <= 0.0 {
        return rune_from_srgb(vec4<f32>(0.0, 0.0, 0.0, 0.0));
    }
    let rgb = colsum / sumw;
    return rune_from_srgb(vec4<f32>(rgb, alpha));
}

