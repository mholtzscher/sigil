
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

// Six-second defeat overlay. Lettering uses a 100-unit cap height, y down.
fn wasted_hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q = q + dot(q, q.yx + vec2<f32>(33.33));
    return fract((q.x + q.y) * q.x);
}

// Negative in the ink. The face, top light and extrusion share this contour.
fn wasted_letters(p: vec2<f32>) -> f32 {
    let y = p.y;
    let cap = abs(y - 50.0) - 50.0;

    // W: paired tapered cuts and a shorter notch at the foot.
    let w = abs(p.x - 42.0);
    let slit = abs(w - 20.5 + 0.041 * y) - 10.0 + 0.119 * y;
    let foot = w - 0.153 * (y - 51.0);
    var d = max(max(cap, w - 42.0 + 0.096 * y), -min(slit, foot));

    // A: flat crown, narrow counter and low crossbar.
    let a = abs(p.x - 120.0);
    let gap = a - 0.55 - 0.105 * y;
    let counter = max(gap, max(19.0 - y, y - 58.0));
    let legs = max(gap - 0.7, 77.0 - y);
    d = min(d, max(max(cap, a - 19.0 - 0.145 * y), -min(counter, legs)));

    // S: opposing cuts leave a diagonal spine.
    let s = p.x - 188.0;
    let shell_s = max(max(cap, abs(s) - 30.0), (abs(s) + cap - 19.0) * 0.707);
    let upper = max(-10.0 - s, max(19.0 - y, y - 38.0 - 0.23 * s));
    let lower = max(s - 10.0, max(y - 81.0, 62.0 + 0.23 * s - y));
    d = min(d, max(shell_s, -min(upper, lower)));

    // T and E: chisel the ends of the horizontal strokes.
    let tx = abs(p.x - 253.0);
    let bar = max(tx - 30.0, max(y - 21.0, (tx + y - 46.0) * 0.707));
    d = min(d, max(cap, min(bar, tx - 11.5)));

    let e = p.x - 288.0;
    let ends = max(-cap - 20.0, max(e - 56.0, (e - cap - 71.0) * 0.707));
    let middle = max(abs(y - 50.0) - 9.5, e - 49.0 + 0.18 * (y - 50.0));
    d = min(d, max(max(-e, cap), min(e - 21.0, min(ends, middle))));

    // D: square spine with both shoulders cut on the same bias.
    let dx = p.x - 349.0;
    let bowl = max(max(-dx, dx - 62.0), max(cap, (dx + cap - 47.0) * 0.707));
    let hole = max(max(21.0 - dx, dx - 41.0),
        max(cap + 19.0, (dx + cap - 16.0) * 0.707));
    return min(d, max(bowl, -hole));
}

// Expand two fields of motes out of the cap line and baseline.
// Only the cell under this pixel needs to be evaluated.
fn wasted_dust(p: vec2<f32>, age: f32, seed: f32, aa: f32) -> f32 {
    let flight = 1.0 - exp(-age * (3.5 + seed));
    let span = vec2<f32>(23.0 + flight * (5.0 + seed), 9.0 + flight * (10.0 + seed));
    let drift = vec2<f32>(age * (seed - 2.0) * 2.2, age * (1.8 + seed));
    let grid = (p - drift) / span;
    let cell = floor(grid);
    let id = cell + vec2<f32>(seed * 17.3, 5.9);
    let h = wasted_hash(id);
    let scatter = vec2<f32>(wasted_hash(id + 4.7), wasted_hash(id + 21.2));
    let origin = cell + 0.2 + scatter * 0.6;
    let band = abs(abs(origin.y) - 4.9);
    if abs(origin.x) > 9.0 || band > 2.7 || h < 0.42 {
        return 0.0;
    }
    let delta = (grid - origin) * span;
    let axis = normalize(origin);
    let streak = max(abs(dot(delta, axis)) - 1.9 * (1.0 - flight) * h, 0.0);
    let r = length(vec2<f32>(streak, dot(delta, vec2<f32>(-axis.y, axis.x))));
    let size = 0.18 + 0.59 * h * h;
    let mote = 1.0 - smoothstep(size - aa, size + aa, r);
    let glow = 0.29 * (1.0 - smoothstep(0.0, size * 3.7, r));
    return (mote + glow) * (1.0 - smoothstep(0.15, 0.6 + 4.6 * scatter.x, age));
}

// Premultiplied compositing internally, straight sRGB at the Rune boundary.
fn wasted_over(base: vec4<f32>, rgb: vec3<f32>, opacity: f32) -> vec4<f32> {
    return mix(base, vec4<f32>(rgb, 1.0), clamp(opacity, 0.0, 1.0));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = rune_param(0u);
    if t <= 0.0 || t >= 6.0 {
        return rune_from_srgb(vec4<f32>(0.0));
    }
    let size = max(u_rune.layer_size, vec2<f32>(1.0));
    let px = in.uv * u_rune.pixel_size - u_rune.layer_offset - 0.5 * size;
    let age = max(t - 1.05, 0.0);
    let hit = step(1.05, t) * exp(-age * 14.0);
    let kick = 1.0 - smoothstep(0.03, 0.30, t);
    let shake = vec2<f32>(sin(84.0 * t), sin(109.0 * t)) * kick * 0.055;
    let lens = px / size - shake;
    let radial = dot(lens, lens);
    let rim = smoothstep(0.035, 0.45, radial);
    let veil = smoothstep(0.10, 0.96, t);
    let tint = mix(vec3<f32>(0.058, 0.051, 0.064), vec3<f32>(0.255, 0.008, 0.032), rim);
    var film = vec4<f32>(tint, 1.0) * veil * (0.34 + 0.39 * rim);
    let flash = smoothstep(0.0, 0.045, t) * (1.0 - smoothstep(0.045, 0.30, t));
    film = wasted_over(film, vec3<f32>(1.0, 0.98, 0.95),
        flash * (0.10 + 0.24 * exp(-radial * 6.5)));

    if t > 0.88 {
        let unit = min(size.x / 553.0, size.y / 295.0);
        let jolt = vec2<f32>(sin(age * 96.0), sin(age * 79.0)) * hit * 4.6;
        let pos = px / unit - jolt;
        if age > 0.0 && abs(pos.y) < 205.0 {
            let dust = wasted_dust(pos, age, 1.0, 0.65 / unit)
                + wasted_dust(pos, age, 3.0, 0.65 / unit);
            let heat = exp(-age * 1.65);
            film = wasted_over(film, vec3<f32>(1.0, 0.32 + 0.42 * heat, 0.17 + 0.29 * heat),
                dust * (0.52 + 0.48 * heat));
        }

        // Accelerate into a hard stop at 1.05 s, then push in slowly.
        let fall = clamp((t - 0.88) / 0.17, 0.0, 1.0);
        let approach = 1.0 - fall * fall;
        let zoom = 1.0 + 0.54 * approach + 0.075 * smoothstep(1.05, 5.0, t);
        let q = pos / zoom + vec2<f32>(0.0, 14.0 * approach);
        let p = vec2<f32>(q.x + 0.098 * q.y + 205.5, q.y + 50.0);
        let aa = 0.68 / (unit * zoom);
        if abs(q.y) < 82.0 && abs(q.x) < 240.0 {
            let reveal = smoothstep(0.88, 1.015, t);
            let d = wasted_letters(p);
            let back = wasted_letters(p - vec2<f32>(1.9, 4.5));
            let shade = min(d, back);
            film = wasted_over(film, vec3<f32>(0.024, 0.005, 0.012),
                reveal * 0.53 * (1.0 - smoothstep(0.0, 17.0, shade)));
            film = wasted_over(film, vec3<f32>(0.065, 0.004, 0.015),
                reveal * (1.0 - smoothstep(1.5 - aa, 1.5 + aa, shade)));
            film = wasted_over(film, vec3<f32>(0.32, 0.014, 0.039),
                reveal * (1.0 - smoothstep(-aa, aa, back)));

            if d < aa + 1.0 {
                let tooth = wasted_hash(floor(p * 1.48));
                let fleck = wasted_hash(floor(vec2<f32>(p.x * 0.51, (p.y + p.x * 0.19) * 2.7)));
                let wear = smoothstep(0.86, 0.99, 0.55 * tooth + 0.45 * fleck);
                let edge = d + wear * 0.88;
                let top = wasted_letters(p - vec2<f32>(0.42, 0.84));
                let glint = smoothstep(-aa, aa, top) * (0.34 + tooth * 0.30);
                var ink = mix(vec3<f32>(1.0, 0.127, 0.185), vec3<f32>(0.75, 0.012, 0.097),
                    smoothstep(0.0, 106.0, p.y));
                // Shade the bevel from the directional change in the letter distance.
                let slope = clamp((top - d) / 0.94, -1.0, 1.0);
                let bevel = 1.0 - smoothstep(0.0, 2.4, abs(edge));
                ink *= (0.94 + tooth * 0.085 - 0.65 * wear) * (1.0 + 0.39 * slope * bevel);
                ink += vec3<f32>(0.10, 0.22, 0.16) * bevel * max(slope, 0.0);
                ink += vec3<f32>(0.14, 0.13, 0.07) * hit;
                ink = mix(ink, vec3<f32>(1.0, 0.64, 0.47), glint);
                film = wasted_over(film, ink, reveal * (1.0 - smoothstep(-aa, aa, edge)));
            }
        }
    }
    let grain = wasted_hash(floor(px) + floor(t * 24.0) * vec2<f32>(31.0, 17.0)) - 0.5;
    let rgb = film.rgb / max(film.a, 0.0001) + grain * 0.056;
    let fade = 1.0 - smoothstep(5.0, 6.0, t);
    return rune_from_srgb(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), film.a * fade));
}

