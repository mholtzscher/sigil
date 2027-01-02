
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

// "This Is Fine": rising fire and embers over a transparent backdrop.

fn fire_hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q = q + dot(q, q.yx + vec2<f32>(33.33, 33.33));
    return fract((q.x + q.y) * q.x);
}

fn fire_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = fire_hash(i);
    let b = fire_hash(i + vec2<f32>(1.0, 0.0));
    let c = fire_hash(i + vec2<f32>(0.0, 1.0));
    let d = fire_hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fire_octave(p: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(1.68 * p.x - 1.21 * p.y, 1.21 * p.x + 1.68 * p.y)
        + vec2<f32>(17.9, 31.3);
}

fn fire_fbm(p: vec2<f32>) -> f32 {
    let q = fire_octave(p);
    let r = fire_octave(q);
    return 0.54 * fire_noise(p) + 0.27 * fire_noise(q)
        + 0.13 * fire_noise(r) + 0.06 * fire_noise(fire_octave(r));
}

// Trace a short section of each ember's trajectory back from its head.
fn fire_embers(x: f32, y: f32, t: f32, cols: f32, seed: f32) -> f32 {
    let id = floor(x * cols);
    let clock = t * (0.45 + 0.4 * fire_hash(vec2<f32>(id, seed)))
        + fire_hash(vec2<f32>(id, seed + 8.7));
    let age = fract(clock);
    let key = vec2<f32>(id, floor(clock) + seed);
    let a = fire_hash(key);
    let b = fire_hash(key + vec2<f32>(11.7, 26.3));
    let dy = 0.035 + age * (0.20 + 0.29 * a) - y;
    if (dy < -0.018 || dy > 0.045) {
        return 0.0;
    }
    let lag = max(dy, 0.0);
    let drift = 0.18 * sin(11.0 * age + a * 37.0 - lag * 39.0);
    let dx = (fract(x * cols) - 0.40 - b * 0.20 - drift) / cols;
    let radius = (0.027 + 0.038 * b) / cols;
    let d = vec2<f32>(dx, dy * 0.72) / radius;
    let rr = dot(d, d);
    let head = exp(-rr) + 0.24 * exp(-rr * 0.085);
    let tail = 0.65 * exp(-d.x * d.x * 1.6 - abs(d.y) * 0.22)
        * smoothstep(0.0, radius, dy) * (1.0 - smoothstep(0.02, 0.045, dy));
    let flicker = 0.82 + 0.18 * sin(17.0 * t + b * 53.0);
    return (head + tail) * flicker * smoothstep(0.0, 0.13, age)
        * (1.0 - smoothstep(0.55, 1.0, age));
}

// Integrate the diffuse rear flame and a faster sheet of hot gas.
// Return premultiplied sRGB until the final conversion for Rune.
fn fire_plume(x: f32, y: f32, t: f32) -> vec4<f32> {
    let flow = vec2<f32>(x * 9.0, y * 11.0 - t * 3.6);
    let roll = fire_fbm(flow) - 0.5;
    let eddy = fire_fbm(flow * 1.71 + vec2<f32>(roll * 2.1 + 41.7, -t * 0.9)) - 0.5;
    let bend = (0.042 + 0.105 * smoothstep(0.0, 0.18, y)) * roll + 0.028 * eddy;
    let p = vec2<f32>(x + bend, y + eddy * 0.051);
    let fuel = fire_noise(vec2<f32>(p.x * 11.5, t * 0.83 + 37.1)) - 0.5;
    let rear = fire_fbm(p * vec2<f32>(21.0, 7.5) - vec2<f32>(2.7, t * 2.3)) - 0.5;
    let front = fire_fbm(vec2<f32>((p.x + eddy * 0.018) * 46.0, p.y * 13.0 - t * 5.6)) - 0.5;

    // Falling density breaks the rising sheets into detached curls.
    let plume = 0.30 + 0.52 * fuel + 1.16 * rear + 0.32 * eddy - 2.99 * y;
    let sheet = 0.31 + 0.38 * fuel + 1.08 * front + 0.48 * rear - 3.95 * y;
    let fold = 1.0 - smoothstep(0.0, 0.063, abs(sheet - 0.035));
    let filament = fold * smoothstep(-0.17, 0.24, plume + 0.13);
    // Advect fine hot ribbons with the same distortion as the broad flame.
    let curl = fire_noise(vec2<f32>(p.x * 143.0 + 3.1 * front, p.y * 41.0 - t * 13.0));
    let ribbon = (curl - 0.5) * smoothstep(0.0, 0.09, y);
    let density = max(plume * 0.78, sheet) + 0.078 * filament + 0.079 * ribbon;
    let heat = clamp(1.43 * density + 0.30 * front + 0.19 * filament + 0.11 + 0.21 * ribbon, 0.0, 1.0);
    let flame = vec3<f32>(
        0.63 + 0.37 * (1.0 - exp(-8.0 * heat)),
        0.022 + heat * (1.36 - 0.39 * heat),
        0.012 + heat * heat * (0.16 + 0.68 * heat * heat),
    );
    let edge = 1.0 - smoothstep(0.19, 0.285, y);
    let body = smoothstep(-0.094, 0.18, density) * edge;
    let glow = 0.36 * smoothstep(-0.38, 0.22, plume + 0.28 * roll) * edge;
    let smoke = 0.13 * smoothstep(0.0, 0.31, rear + roll * 0.6)
        * smoothstep(0.08, 0.19, y) * (1.0 - smoothstep(0.20, 0.34, y));
    let haze = vec3<f32>(0.36, 0.29, 0.27) * smoke * (1.0 - glow)
        + vec3<f32>(1.0, 0.23, 0.026) * glow;
    let alpha = body + (glow + smoke * (1.0 - glow)) * (1.0 - body);
    return vec4<f32>(flame * body + haze * (1.0 - body), alpha);
}
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = clamp(rune_param(0u), 0.0, 8.0);
    let uv = (in.uv * u_rune.pixel_size - u_rune.layer_offset) / u_rune.layer_size;
    let aspect = u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0);
    let sx = uv.x * aspect;
    let hgt = 1.0 - uv.y;

    // Grow in over the first half second; shrink and fade out before 8 s.
    let grow = smoothstep(0.0, 0.5, t);
    let fade = 1.0 - smoothstep(6.8, 7.9, t);
    let env_alpha = grow * fade;
    let top_scale = mix(0.30, 1.0, grow) * mix(0.40, 1.0, fade);

    if (hgt > 0.55 || env_alpha <= 0.0) {
        return vec4<f32>(0.0);
    }
    let y = hgt / top_scale;
    var fire = vec4<f32>(0.0);
    if (y < 0.34) {
        fire = fire_plume(sx, y, t);
    }
    let embers = min(1.0, fire_embers(sx, hgt, t, 27.0, 3.7)
        + fire_embers(sx, hgt, t, 47.0, 19.3));
    let spark = mix(vec3<f32>(1.0, 0.22, 0.015), vec3<f32>(1.0, 0.89, 0.47), embers);
    let premult = fire.rgb * (1.0 - embers) + spark * embers;
    let alpha = fire.a * (1.0 - embers) + embers;
    let out_col = premult / max(alpha, 0.0001);
    return rune_from_srgb(vec4<f32>(out_col, clamp(alpha * env_alpha, 0.0, 1.0)));
}

