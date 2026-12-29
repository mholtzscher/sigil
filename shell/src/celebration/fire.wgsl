// "This Is Fine": stylized flame tongues along the bottom edge, with
// rising sparks and embers. Elapsed seconds arrive in rune_param(0u);
// the effect lives 8 s and fades out over its final second.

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

fn fire_fbm(p: vec2<f32>) -> f32 {
    return fire_noise(p) * 0.62
        + fire_noise(p * 2.17 + vec2<f32>(19.19, 7.71)) * 0.38;
}

// One ember per column: it rises over its own lifetime, sways as it climbs
// and fades in and out so the wrap is invisible. Returns intensity 0..1.
fn fire_embers(
    sx: f32,
    hgt: f32,
    t: f32,
    cols: f32,
    seed: f32,
    size_scale: f32,
    bright_scale: f32,
) -> f32 {
    let cell_u = sx * cols;
    let cx = floor(cell_u);
    let fx = fract(cell_u);
    let h1 = fire_hash(vec2<f32>(cx, seed));
    let h2 = fire_hash(vec2<f32>(cx + 31.7, seed + 17.3));
    let h3 = fire_hash(vec2<f32>(cx + 57.1, seed + 43.9));
    let h4 = fire_hash(vec2<f32>(cx + 91.3, seed + 71.7));
    let h5 = fire_hash(vec2<f32>(cx + 13.9, seed + 5.7));
    let period = mix(1.7, 3.4, h1);
    let life = fract(t / period + h2 * 11.0);
    let y_pos = life * mix(0.34, 0.66, h3);
    let x_pos = 0.32 + 0.36 * h4 + 0.10 * sin(t * (1.3 + h1) + h5 * 39.0);
    let rr = (0.10 + 0.13 * h5) * size_scale;
    let dc = length(vec2<f32>(fx - x_pos, (hgt - y_pos) * cols));
    let spark_core = 1.0 - smoothstep(rr * 0.35, rr, dc);
    let halo = (1.0 - smoothstep(rr, rr * 2.8, dc)) * 0.30;
    let flick = 0.55 + 0.45 * sin(t * (5.0 + 9.0 * h2) + h1 * 47.0);
    let life_fade = smoothstep(0.0, 0.12, life) * (1.0 - smoothstep(0.75, 1.0, life));
    return clamp(life_fade * flick * (0.45 + 0.55 * h4) * bright_scale * (spark_core + halo), 0.0, 1.0);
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

    // Flame tongues: warp x by rising turbulent noise (sampled against
    // height and time) so each tongue bends and curls as it climbs, then
    // carve repeated tapered cells with widely varied peaks. Valleys sit
    // low so neighbouring tongues read as separate flames, not one wavy
    // band. Peak heights crossfade between hashed buckets over time.
    let warp_rise = fire_fbm(vec2<f32>(sx * 3.0 + 5.0, hgt * 4.0 - t * 2.6));
    let warp_detail = fire_noise(vec2<f32>(sx * 7.0 - 2.0, hgt * 8.0 - t * 4.2));
    let sx_warped = sx
        + (warp_rise - 0.5) * 0.30
        + (warp_detail - 0.5) * 0.12
        + sin(hgt * 10.0 - t * 3.5 + sx * 5.0) * 0.020 * smoothstep(0.02, 0.30, hgt);

    let tongue_time = t * 0.55;
    let tongue_bucket = floor(tongue_time);
    let tongue_blend = smoothstep(0.0, 1.0, fract(tongue_time));

    let tongue_u = sx_warped * 5.5;
    let tongue_cell = floor(tongue_u);
    let tongue_d = abs(fract(tongue_u) - 0.5) * 2.0;
    let tongue_shape = pow(max(0.0, 1.0 - tongue_d), 0.72);
    let tongue_peak_a = fire_hash(vec2<f32>(tongue_cell, 101.3 + tongue_bucket * 17.0));
    let tongue_peak_b = fire_hash(vec2<f32>(tongue_cell, 101.3 + (tongue_bucket + 1.0) * 17.0));
    let tongue_peak = mix(
        mix(0.10, 0.31, pow(tongue_peak_a, 1.25)),
        mix(0.10, 0.31, pow(tongue_peak_b, 1.25)),
        tongue_blend,
    );
    var top_base = 0.035 + (tongue_peak - 0.035) * tongue_shape;

    // Smaller, offset secondary tongues peeking between the primaries.
    let sec_time = t * 0.90;
    let sec_bucket = floor(sec_time);
    let sec_blend = smoothstep(0.0, 1.0, fract(sec_time));
    let sec_u = sx_warped * 10.5 + 3.71;
    let sec_cell = floor(sec_u);
    let sec_d = abs(fract(sec_u) - 0.5) * 2.0;
    let sec_shape = pow(max(0.0, 1.0 - sec_d), 1.10);
    let sec_peak_a = fire_hash(vec2<f32>(sec_cell, 57.7 + sec_bucket * 29.0));
    let sec_peak_b = fire_hash(vec2<f32>(sec_cell, 57.7 + (sec_bucket + 1.0) * 29.0));
    let sec_peak = mix(
        mix(0.055, 0.175, pow(sec_peak_a, 1.20)),
        mix(0.055, 0.175, pow(sec_peak_b, 1.20)),
        sec_blend,
    );
    let sec_top = 0.035 + (sec_peak - 0.035) * sec_shape;
    top_base = max(top_base, sec_top);

    let rise1 = fire_fbm(vec2<f32>(sx * 6.0 + 5.0, hgt * 4.5 - t * 2.8));
    let rise2 = fire_noise(vec2<f32>(sx * 13.0 - 2.0, hgt * 9.0 - t * 5.0));
    let flame_top = clamp(top_base, 0.035, 0.32) * top_scale;

    // Heat: 0 at the tips, 1 at the base, warped by the rising turbulence
    // so yellow cores climb into the taller tongues. Base stays hottest.
    let heat0 = clamp((flame_top - hgt) / max(flame_top, 0.03), 0.0, 1.0);
    var heat = clamp(pow(heat0, 0.72) + (rise1 - 0.5) * 0.28 + (rise2 - 0.5) * 0.12, 0.0, 1.0);
    heat = mix(heat, 1.0, (1.0 - smoothstep(0.0, 0.055, hgt)) * 0.5);

    // Stylized colour bands: deep red outline to a pale yellow core.
    var flame_col = vec3<f32>(0.62, 0.08, 0.02);
    flame_col = mix(flame_col, vec3<f32>(0.90, 0.22, 0.03), smoothstep(0.08, 0.20, heat));
    flame_col = mix(flame_col, vec3<f32>(0.98, 0.48, 0.05), smoothstep(0.32, 0.46, heat));
    flame_col = mix(flame_col, vec3<f32>(0.99, 0.62, 0.07), smoothstep(0.54, 0.66, heat));
    flame_col = mix(flame_col, vec3<f32>(1.0, 0.85, 0.25), smoothstep(0.74, 0.84, heat));
    flame_col = mix(flame_col, vec3<f32>(1.0, 0.95, 0.62), smoothstep(0.90, 0.97, heat));

    let flame_a = smoothstep(-0.0025, 0.0025, flame_top - hgt);
    // Faint warm haze hugging the silhouette, hidden under the flame body.
    let glow_a = (1.0 - smoothstep(0.0, 0.05, hgt - flame_top)) * 0.14;
    let glow_col = vec3<f32>(0.85, 0.25, 0.02);

    let embers = clamp(
        fire_embers(sx, hgt, t, 30.0, 3.7, 1.15, 1.0)
            + fire_embers(sx, hgt, t, 58.0, 19.3, 0.65, 0.85),
        0.0, 1.0,
    );
    let spark_col = mix(vec3<f32>(1.0, 0.42, 0.04), vec3<f32>(1.0, 0.86, 0.32), embers);

    // Straight-alpha "over" compositing: glow, then flame, then embers.
    var premult = glow_col * glow_a;
    var alpha = glow_a;
    premult = premult + flame_col * flame_a * (1.0 - alpha);
    alpha = alpha + flame_a * (1.0 - alpha);
    premult = premult + spark_col * embers * (1.0 - alpha);
    alpha = alpha + embers * (1.0 - alpha);

    let out_col = premult / max(alpha, 0.0001);
    return rune_from_srgb(vec4<f32>(out_col, clamp(alpha * env_alpha, 0.0, 1.0)));
}
