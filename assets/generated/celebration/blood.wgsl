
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

// "Blood Rain": viscous dark-crimson blood swells at the top edge and
// drips down transparent glass in thick, meandering runnels. Thicker waves
// form in a runnel, catch the larger drop ahead, merge into it and surge
// it onward. Streams land in a deep glossy pool that starts as separate
// puddles along the bottom edge, joins up, and rises to about a quarter
// of the height by 10 s, its undulating surface catching thin highlights
// and rippling where the streams fall in. Elapsed seconds arrive in
// rune_param(0u); the effect lives 12 s (representative frame at 6 s)
// and is transparent by 12 s.
// y grows downward.

fn blood_hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q = q + dot(q, q.yx + vec2<f32>(33.33, 33.33));
    return fract((q.x + q.y) * q.x);
}

fn blood_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = blood_hash(i);
    let b = blood_hash(i + vec2<f32>(1.0, 0.0));
    let c = blood_hash(i + vec2<f32>(0.0, 1.0));
    let d = blood_hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Head position, radius, slide fraction and cycle phase. The pool uses
// this same motion to locate impacts, including the surge at a merger.
fn blood_flow(col: f32, seed: f32, cols: f32, t: f32, speed: f32, density: f32) -> vec4<f32> {
    let h1 = blood_hash(vec2<f32>(col, seed));
    let h2 = blood_hash(vec2<f32>(col * 1.37 + 3.1, seed * 1.71));
    let h3 = blood_hash(vec2<f32>(col * 2.53 + 7.7, seed + 5.3));
    let h5 = blood_hash(vec2<f32>(col * 6.71 + 17.3, seed + 9.1));
    let h6 = blood_hash(vec2<f32>(col * 8.17 + 23.7, seed * 3.19));
    let h7 = blood_hash(vec2<f32>(col * 9.43 + 29.3, seed + 13.7));
    let dur = mix(3.4, 5.8, h1) * speed;
    let raw = (t + h2 * dur) / dur;
    let cyc = floor(raw);
    let u = fract(raw);
    let gate = blood_hash(vec2<f32>(col * 3.17 + seed * 7.1, cyc * 19.73 + seed));
    if gate > clamp(density + 0.22 * sin(cyc * 1.93 + seed * 1.7 + h1 * 1.5), 0.55, 0.99) {
        return vec4<f32>(-1.0, 0.0, 0.0, 0.0);
    }

    let swell = mix(0.26, 0.42, h3);
    let merge_at = swell + (1.0 - swell) * mix(0.42, 0.62, h5);
    let surge = smoothstep(merge_at - 0.015, merge_at + 0.05, u);
    let slide = max(0.0, (u - swell) / (1.0 - swell));
    let travel = pow(slide, mix(1.35, 2.10, h6))
        + 0.022 * sin(slide * 12.0 + h1 * 43.0) * slide * (1.0 - slide);
    let growth = smoothstep(0.0, swell, u);
    let radius = mix(0.23, 0.406, h7) * mix(0.35, 1.0, growth)
        * (1.0 - 0.14 * slide) * (1.0 + 0.20 * surge) / cols;
    let y = mix(-radius, radius * (0.1 + h2), growth) + 1.18 * travel + 0.055 * surge;
    return vec4<f32>(y, radius, slide, u);
}

// The winding path stays inside its cell even at the widest point.
// Thin sections have room to stray farther from the centre.
fn blood_path(y: f32, col: f32, cols: f32, phase: f32, radius: f32) -> f32 {
    let bend = 0.54 * sin(y * 9.3 + phase)
        + 0.29 * sin(y * 23.8 + phase * 1.73)
        + 0.12 * sin(y * 57.2 - phase) + 0.05 * sin(y * 113.0 + phase);
    return (col + 0.5) / cols + (0.48 / cols - radius) * bend;
}

// One continuous cross-section from rounded nose through stretched
// shoulders into a draining film. Return optical depth, two components
// of the surface normal and the strength of the reflected light.
fn blood_film(pa: vec2<f32>, t: f32, cols: f32, seed: f32, speed: f32, density: f32) -> vec4<f32> {
    let col = floor(pa.x * cols);
    let flow = blood_flow(col, seed, cols, t, speed, density);
    let rx = flow.y;
    let behind = flow.x - pa.y;
    if rx <= 0.0 || behind < -1.6 * rx {
        return vec4<f32>(0.0);
    }
    let phase = blood_hash(vec2<f32>(col, seed + 13.7)) * 39.0;
    let variation = blood_hash(vec2<f32>(col + 2.1, seed + 4.7));
    let z = behind / rx;
    let nose = max(-z, 0.0) / (1.06 + 0.42 * flow.z);
    let shoulder = 1.0 - smoothstep(0.0, 2.0 + 2.8 * variation, z);
    let age = smoothstep(0.04, 0.45, behind);
    let grain = blood_noise(vec2<f32>(col + seed, pa.y * 22.0 + phase - t * 0.16));
    let pinch = blood_noise(vec2<f32>(col * 3.7, pa.y * 8.5 + phase));
    let film = 0.43 + 0.31 * variation + 0.32 * (grain - 0.5)
        - age * (0.21 + 0.56 * smoothstep(0.62, 0.97, pinch));
    // A thickening in the trail runs forward and joins the head.
    let merger = mix(0.42, 0.62, blood_hash(vec2<f32>(col * 6.71 + 17.3, seed + 9.1)));
    let gap = max(merger - flow.z, 0.0) * flow.x * 2.8;
    let pulse = (1.0 - smoothstep(0.0, 2.3, abs(z - gap / rx)))
        * smoothstep(0.08, 0.24, flow.z);
    let width = rx * mix(clamp(film + 0.27 * pulse, 0.0, 0.94), 1.0, shoulder);
    if width < 0.00018 {
        return vec4<f32>(0.0);
    }
    let cx = blood_path(pa.y, col, cols, phase, width);
    let nx = (pa.x - cx) / width;
    let section = 1.0 - nx * nx - nose * nose;
    if section <= 0.0 {
        return vec4<f32>(0.0);
    }
    let fade = smoothstep(0.0, 0.025, flow.w) * (1.0 - smoothstep(0.95, 1.0, flow.w));
    let depth = sqrt(section) * (0.57 + 40.0 * width)
        * mix(0.64 + 0.27 * grain, 1.16, shoulder) * fade;
    let ny = nose - 1.45 * shoulder * (1.0 - shoulder) + (grain - 0.5) * 0.34;
    return vec4<f32>(depth, nx, ny, (0.16 + 0.84 * grain) * (0.36 + 0.64 * shoulder));
}

// At crossings the fuller stream defines the surface, while both
// contribute to absorption. No trail is painted across a head.
fn blood_join(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    if a.x <= 0.0 { return b; }
    if b.x <= 0.0 { return a; }
    let weight = smoothstep(-0.16, 0.16, b.x - a.x);
    return vec4<f32>(a.x + b.x, mix(a.yzw, b.yzw, weight));
}

fn blood_light(film: vec4<f32>) -> vec4<f32> {
    let depth = film.x;
    let transmission = exp(-1.43 * depth);
    let alpha = 1.0 - exp(-3.8 * depth);
    let nx = film.y;
    let ny = film.z;
    let red = vec3<f32>(0.22, 0.004, 0.026)
        + vec3<f32>(0.65, 0.034, 0.056) * transmission;
    let bounce = smoothstep(0.45, 0.96, nx * 0.74 + ny * 0.66);
    let strip = nx + 0.64 - ny * 0.27 + ny * ny * 0.46;
    let key = exp(-strip * strip * 103.0) * (1.0 - smoothstep(0.1, 0.66, ny));
    let soft = exp(-strip * strip * 12.0);
    let lip = exp(-abs(ny - 0.79 + nx * nx * 0.55) * 22.0);
    // A narrow cool reflection on the opposite wall follows the liquid normal.
    let rim_axis = nx - 0.79 + 0.24 * ny;
    let rim_light = exp(-rim_axis * rim_axis * 185.0) * smoothstep(0.18, 0.83, depth);
    let spec = min(1.0, (key * 0.83 + soft * 0.18 + lip * 0.28 + rim_light * 0.43) * film.w);
    let col = mix(red + vec3<f32>(0.30, 0.019, 0.016) * bounce,
        vec3<f32>(1.0, 0.89, 0.84), spec);
    return vec4<f32>(col * alpha, alpha);
}

// Query only nearby primary streams, and only in the shallow band
// at the surface. A front spreads from each impact and dies away.
fn pool_ripples(pa: vec2<f32>, t: f32, surface: f32) -> vec3<f32> {
    var ripple = vec3<f32>(0.0);
    for (var i = -1; i <= 1; i = i + 1) {
        let col = floor(pa.x * 21.0) + f32(i);
        let flow = blood_flow(col, 9.3, 21.0, t, 1.45, 0.94);
        let age = flow.x + flow.y * 1.42 - surface;
        if age > 0.0 {
            let phase = blood_hash(vec2<f32>(col, 9.3 + 13.7)) * 39.0;
            let cx = blood_path(surface, col, 21.0, phase, flow.y * 0.76);
            let dx = abs(pa.x - cx);
            let strength = smoothstep(0.0, 0.034, age) * (1.0 - smoothstep(0.12, 0.46, age))
                * (1.0 - smoothstep(0.032, 0.047, dx)) * (1.0 - smoothstep(0.95, 1.0, flow.w));
            let contact = exp(-dx * dx * 4500.0) * strength;
            let front = length(vec2<f32>(dx, (pa.y - surface - 0.008) * 3.5)) - age * 0.16;
            let wave = sin(front * 345.0) * exp(-abs(front) * 60.0) * strength;
            ripple += vec3<f32>(contact * 0.009 + sin(dx * 240.0 - age * 35.0) * strength * 0.003,
                wave, contact);
        }
    }
    return ripple;
}
// Depth of the pool at this column (surface height above the bottom
// edge). Separate puddles appear along the bottom first; the continuous
// level then rises past them and they join into one body reaching
// ~0.25 of the height by 10 s. The surface undulates and its edge is
// broken by slow noise, so it never reads as a flat stripe.
fn pool_depth_at(pa: vec2<f32>, t: f32) -> f32 {
    let rise = smoothstep(1.2, 10.0, t);
    let level = 0.25 * pow(rise, 1.5);

    let cells_per_unit = 4.0;
    let cell = floor(pa.x * cells_per_unit);
    let cw = 1.0 / cells_per_unit;
    let h1 = blood_hash(vec2<f32>(cell, 71.3));
    let h2 = blood_hash(vec2<f32>(cell * 1.73 + 2.9, 19.7));
    let h3 = blood_hash(vec2<f32>(cell * 2.39 + 6.1, 43.1));
    let h4 = blood_hash(vec2<f32>(cell * 3.71 + 9.4, 7.9));
    let cx = (cell + 0.5 + (h1 - 0.5) * 0.45) * cw;
    let rad = cw * mix(0.29, 0.49 - abs(h1 - 0.5) * 0.45, h2);
    let q = clamp(1.0 - pow(abs(pa.x - cx) / max(rad, 0.001), 2.0), 0.0, 1.0);
    let appear = mix(0.5, 3.4, h3);
    let pgrow = smoothstep(appear, appear + 2.4, t);
    let rim_noise = 0.82 + 0.36 * blood_noise(vec2<f32>(pa.x * 26.0, cell * 3.7 + 11.0));
    let puddle = mix(0.020, 0.055, h4) * pgrow * pow(q, 1.35) * rim_noise;

    let und_amp = 0.011 * smoothstep(0.003, 0.05, level);
    let und = (sin(pa.x * 11.0 + t * 1.05) * 0.55
        + sin(pa.x * 27.0 - t * 1.65 + 1.7) * 0.30
        + sin(pa.x * 53.0 + t * 2.2) * 0.15) * und_amp;
    let edge = (blood_noise(vec2<f32>(pa.x * 9.0, t * 0.08)) - 0.5)
        * 0.010 * smoothstep(0.01, 0.12, level);
    let fine = (blood_noise(vec2<f32>(pa.x * 68.0, t * 0.32)) - 0.5) * und_amp * 0.37;
    return max(level + und + edge + fine, puddle);
}

// The liquid is opaque below its contact line. Reflections are confined
// to the curved meniscus and shallow ripples, with a dark trough below.
fn pool_layer(pa: vec2<f32>, t: f32) -> vec4<f32> {
    if pa.y < 0.70 {
        return vec4<f32>(0.0);
    }
    let total = pool_depth_at(pa, t);
    let surface = 1.0 - total;
    let depth = pa.y - surface;
    if total <= 0.0001 || depth < -0.026 {
        return vec4<f32>(0.0);
    }
    var rip = vec3<f32>(0.0);
    if depth < 0.065 {
        rip = pool_ripples(pa, t, surface) * smoothstep(0.0, 0.018, total)
            * (1.0 - smoothstep(0.034, 0.065, depth));
    }
    let below = depth + rip.x;
    let mask = smoothstep(-0.0008, 0.0008, below) * smoothstep(0.0001, 0.001, total);
    if mask <= 0.0 {
        return vec4<f32>(0.0);
    }
    let cloud = blood_noise(vec2<f32>(pa.x * 8.0, pa.y * 19.0 - t * 0.09));
    let wine = vec3<f32>(0.105, 0.002, 0.018)
        + vec3<f32>(0.30, 0.011, 0.027) * exp(-max(depth, 0.0) * 10.0) * (0.72 + cloud * 0.47);
    var col = wine;
    if below < 0.045 {
        let patchiness = blood_noise(vec2<f32>(pa.x * 39.0 + t * 0.38, 3.1 + t * 0.24));
        let grain = blood_noise(vec2<f32>(pa.x * 143.0, t * 0.65));
        let light = smoothstep(0.31, 0.87, patchiness * 0.71 + grain * 0.29);
        let crest = below - 0.0013 - 0.0028 * patchiness;
        let glint = exp(-abs(crest) * 740.0) * (0.10 + 0.80 * light);
        let rim = exp(-abs(below) * 190.0);
        let trough = exp(-abs(below - 0.009) * 215.0);
        col *= 1.0 - 0.47 * trough - 0.29 * rip.z;
        col += vec3<f32>(0.39, 0.031, 0.023) * (rim + 0.36 * rip.y);
        let reflection = glint + max(0.0, rip.y) * (0.27 + 0.40 * light);
        col = mix(col, vec3<f32>(1.0, 0.86, 0.79), clamp(reflection, 0.0, 1.0));
    }
    return vec4<f32>(col * mask, mask);
}
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = clamp(rune_param(0u), 0.0, 12.0);
    let uv = (in.uv * u_rune.pixel_size - u_rune.layer_offset)
        / max(u_rune.layer_size, vec2<f32>(1.0));
    let aspect = u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0);
    let pa = vec2<f32>(uv.x * aspect, uv.y);

    let grow = smoothstep(0.0, 0.8, t);
    let fade_out = 1.0 - smoothstep(10.1, 12.0, t);
    let env = grow * fade_out;

    let pool = pool_layer(pa, t);
    var premult = pool.rgb;
    var alpha = pool.a;
    if alpha < 1.0 {
        let sec = blood_film(pa, t, 42.0, 41.7, 1.9, 0.95);
        let mid = blood_film(pa, t, 28.0, 23.9, 1.55, 0.92);
        let prim = blood_film(pa, t, 21.0, 9.3, 1.45, 0.94);
        let drops = blood_light(blood_join(blood_join(sec, mid), prim));
        premult += drops.rgb * (1.0 - alpha);
        alpha += drops.a * (1.0 - alpha);

        if pa.y < 0.09 {
            let stain = blood_noise(vec2<f32>(pa.x * 16.0, 7.31));
            let top_a = (1.0 - smoothstep(0.0, 0.09, pa.y))
                * smoothstep(0.35, 0.72, stain) * 0.48;
            premult += vec3<f32>(0.32, 0.010, 0.040) * top_a * (1.0 - alpha);
            alpha += top_a * (1.0 - alpha);
        }
    }
    let out_alpha = clamp(alpha * env, 0.0, 1.0);
    if out_alpha <= 0.001 {
        return rune_from_srgb(vec4<f32>(0.0, 0.0, 0.0, 0.0));
    }
    let rgb = premult / max(alpha, 0.0001);
    return rune_from_srgb(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), out_alpha));
}

