// "Blood Rain": viscous dark-crimson blood swells at the top edge and
// drips down transparent glass in thick, meandering runnels. Small beads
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

// Slightly meandering centreline of one runnel at height y.
fn centre_x(y: f32, base_x: f32, amp: f32, phase: f32) -> f32 {
    return base_x
        + amp * (sin(y * 6.1 + phase) * 0.55
            + sin(y * 11.3 + phase * 1.73) * 0.30
            + sin(y * 21.7 - phase * 0.9) * 0.15);
}

// Shading for one bulbous teardrop head in local ellipse coordinates
// (lx, ly span roughly -1..1). Top-left light, deep wine shadow low and
// to the opposite side, a red rim on the silhouette and a sharp wet
// specular offset by asym so no two drops glint alike.
fn shade_head(lx: f32, ly: f32, asym: f32) -> vec3<f32> {
    let shade = clamp(0.72 - 0.24 * lx - 0.20 * ly, 0.0, 1.0);
    var col = mix(
        vec3<f32>(0.20, 0.008, 0.035),
        vec3<f32>(0.55, 0.025, 0.065),
        smoothstep(0.08, 0.62, shade),
    );
    col = mix(col, vec3<f32>(0.84, 0.075, 0.105), smoothstep(0.58, 0.92, shade) * 0.75);

    let sil = smoothstep(0.45, 0.98, length(vec2<f32>(lx, ly)));
    let rim_side = clamp(0.55 * lx - 0.35 * ly + 0.35, 0.0, 1.0);
    let rim = sil * smoothstep(0.45, 0.95, rim_side);
    col = mix(col, vec3<f32>(1.0, 0.24, 0.13), rim * 0.70);

    let shadow_side = clamp(0.45 * ly - 0.30 * lx + 0.25, 0.0, 1.0);
    col = mix(
        col,
        vec3<f32>(0.13, 0.004, 0.025),
        smoothstep(0.55, 1.0, shadow_side) * sil * 0.55,
    );

    let spec_x = -0.38 + asym * 0.18;
    let spec_d = length(vec2<f32>(lx - spec_x, (ly + 0.42) * 1.35));
    let spec_core = pow(clamp(1.0 - spec_d / 0.42, 0.0, 1.0), 5.0);
    let spec_soft = exp(-spec_d * spec_d * 7.0) * 0.35;
    let spec2_d = length(vec2<f32>(lx - 0.34 - asym * 0.10, (ly - 0.38) * 1.4));
    let spec2 = exp(-spec2_d * spec2_d * 10.0) * 0.28;
    let crescent = (1.0 - smoothstep(0.05, 0.30, abs(lx + 0.72)))
        * (1.0 - smoothstep(0.5, 0.95, abs(ly + 0.05))) * 0.35;
    col = mix(col, vec3<f32>(1.0, 0.45, 0.30), crescent);
    let spec_total = clamp(spec_core + spec_soft + spec2, 0.0, 1.0);
    col = mix(col, vec3<f32>(1.0, 0.90, 0.84), spec_total * 0.92);
    return clamp(col, 0.0, 1.0);
}

// One layer of runnels: a single procedural drop per horizontal column,
// with its thin fading trail behind it. Returns premultiplied RGBA.
// bead_on enables one trailing bead per column that converges on the
// head, merges, and surges the head downward.
fn drop_layer(
    pa: vec2<f32>,
    t: f32,
    cols: f32,
    seed: f32,
    size_scale: f32,
    alpha_scale: f32,
    bead_on: f32,
    dur_mul: f32,
    density_bias: f32,
) -> vec4<f32> {
    let col = floor(pa.x * cols);
    let col_w = 1.0 / cols;
    let base_x = (col + 0.5) * col_w;
    let h1 = blood_hash(vec2<f32>(col, seed));
    let h2 = blood_hash(vec2<f32>(col * 1.37 + 3.1, seed * 1.71));
    let h3 = blood_hash(vec2<f32>(col * 2.53 + 7.7, seed + 5.3));
    let h4 = blood_hash(vec2<f32>(col * 4.11 + 11.9, seed * 2.33));
    let h5 = blood_hash(vec2<f32>(col * 6.71 + 17.3, seed + 9.1));
    let h6 = blood_hash(vec2<f32>(col * 8.17 + 23.7, seed * 3.19));
    let h7 = blood_hash(vec2<f32>(col * 9.43 + 29.3, seed + 13.7));
    let h8 = blood_hash(vec2<f32>(col * 11.29 + 37.1, seed * 1.13));

    let dur = mix(3.4, 5.8, h1) * dur_mul;
    let raw = (t + h2 * dur) / dur;
    let cyc = floor(raw);
    let u = fract(raw);

    // Density breathes from cycle to cycle, so the rain arrives in waves.
    let gate = blood_hash(vec2<f32>(col * 3.17 + seed * 7.1, cyc * 19.73 + seed));
    let wave_density = clamp(
        density_bias + 0.22 * sin(cyc * 1.93 + seed * 1.7 + h1 * 1.5),
        0.55,
        0.99,
    );
    if gate > wave_density {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let meander_amp = col_w * mix(0.10, 0.26, h3);
    let phase = h4 * 39.0;

    // Swell at the top edge, then slide with a per-column acceleration
    // and a small irregular wobble in the speed.
    let swell_end = mix(0.26, 0.42, h3);
    let merge_u = swell_end + (1.0 - swell_end) * mix(0.42, 0.62, h5);
    let slide_raw = clamp((u - swell_end) / max(1.0 - swell_end, 0.001), 0.0, 1.0);
    let accel_exp = mix(1.35, 2.10, h6);
    var slide = pow(slide_raw, accel_exp);
    slide = clamp(
        slide + 0.022 * sin(slide_raw * 12.0 + h1 * 43.0) * slide_raw * (1.0 - slide_raw),
        0.0,
        1.0,
    );
    var head_y = mix(-0.03, 1.18, slide);
    // The merging bead kicks the head onward.
    let surge = smoothstep(merge_u - 0.015, merge_u + 0.05, u) * bead_on;
    head_y += surge * 0.055;
    let swell_blend = smoothstep(swell_end, swell_end + 0.09, u);
    head_y = mix(0.018, head_y, swell_blend);

    // Bulbous head: grows through the swell (with a faint pulsing),
    // stretches and thins slightly as it speeds up, swells at a merge.
    let base_rx = col_w * mix(0.27, 0.45, h7) * size_scale;
    let swell_grow = pow(smoothstep(0.0, swell_end, u), 0.7);
    var rx = base_rx * mix(0.32, 1.0, swell_grow);
    rx *= 1.0 + 0.06 * sin(u * 34.0 + h2 * 50.0) * (1.0 - swell_grow);
    rx *= mix(1.0, 0.86, slide_raw);
    rx *= 1.0 + 0.38 * surge * (1.0 - 0.30 * slide_raw);
    let ry = rx * mix(1.28, 1.78, slide) * (1.0 + 0.18 * surge);

    // Trail: far thinner than the head, thickest just behind it and
    // gradually thinning and fading further up the runnel, with
    // irregular breaks along its length.
    let behind = head_y - pa.y;
    let trail_on = smoothstep(swell_end - 0.02, swell_end + 0.10, u)
        * (1.0 - smoothstep(0.98, 1.0, u));
    let trail_cx = centre_x(pa.y, base_x, meander_amp, phase);
    let dx_trail = pa.x - trail_cx;
    let thin = blood_noise(vec2<f32>(pa.x * cols * 1.7 + seed, pa.y * 6.0 - t * 0.12));
    let trail_w = max(
        rx * mix(0.36, 0.56, h8) * (0.82 + 0.42 * thin)
            * mix(0.68, 1.0, exp(-max(behind, 0.0) * 0.85)),
        0.0012,
    );
    let trail_fade = mix(0.48, 1.0, exp(-max(behind, 0.0) * 0.65));
    let break_mod = 0.84 + 0.16 * blood_noise(
        vec2<f32>(col * 5.3 + seed, pa.y * 19.0 - slide_raw * 2.0 + h8 * 20.0),
    );
    let trail_mask = (1.0 - smoothstep(trail_w * 0.62, trail_w, abs(dx_trail)))
        * smoothstep(-0.015, 0.015, behind) * trail_on * trail_fade * break_mod;
    let trail_q = dx_trail / max(trail_w * 0.45, 0.0005);
    let centre_glow = exp(-trail_q * trail_q);
    var trail_col = mix(
        vec3<f32>(0.28, 0.010, 0.045),
        vec3<f32>(0.62, 0.040, 0.075),
        clamp(centre_glow * 0.75 + 0.10 * thin, 0.0, 1.0),
    );
    let trail_rim = smoothstep(trail_w * 0.55, trail_w, abs(dx_trail));
    trail_col = mix(trail_col, vec3<f32>(0.88, 0.12, 0.10), trail_rim * 0.45);
    let trail_a = clamp(trail_mask * alpha_scale * 0.97, 0.0, 1.0);

    var premult = trail_col * trail_a;
    var alpha = trail_a;

    // Teardrop head: pinched toward the tail above, bulbous below.
    let head_cx = centre_x(head_y, base_x, meander_amp, phase);
    let lx = (pa.x - head_cx) / max(rx, 0.0005);
    let ly = (pa.y - head_y) / max(ry, 0.0005);
    let lx_adj = lx * (1.0 + 0.80 * max(-ly, 0.0));
    let ly_adj = select(ly * 1.16, ly * 0.94, ly > 0.0);
    let head_d = length(vec2<f32>(lx_adj, ly_adj));
    let head_mask = 1.0 - smoothstep(0.86, 1.04, head_d);
    let cycle_fade = smoothstep(0.0, 0.025, u) * (1.0 - smoothstep(0.95, 1.0, u));
    let head_a = clamp(head_mask * alpha_scale * 0.97 * cycle_fade, 0.0, 1.0);
    if head_a > 0.001 {
        let head_col = shade_head(lx, ly, h8 * 2.0 - 1.0);
        premult = premult + head_col * head_a * (1.0 - alpha);
        alpha = alpha + head_a * (1.0 - alpha);
    }

    // Trailing bead: starts small at the top of the runnel, rides the
    // trail behind the head, converges on it, and is absorbed at the
    // merge (where the surge above kicks the head onward).
    if bead_on > 0.5 {
        let bead_start = swell_end + 0.05;
        let bead_u = clamp(
            (u - bead_start) / max(merge_u - bead_start, 0.001),
            0.0,
            1.0,
        );
        let bead_active = smoothstep(bead_start, bead_start + 0.03, u)
            * (1.0 - smoothstep(merge_u - 0.01, merge_u + 0.035, u));
        if bead_active > 0.001 && bead_u < 1.0 {
            let bead_y = mix(0.02, head_y, pow(bead_u, 1.55));
            let bead_off = (h8 - 0.5) * 0.55 * col_w
                * (1.0 - bead_u) * (1.0 - bead_u);
            let bead_cx = centre_x(bead_y, base_x, meander_amp, phase) + bead_off;
            let bead_grow = smoothstep(0.0, 0.22, bead_u);
            let brx = max(base_rx * 0.58 * bead_grow * (0.65 + 0.55 * bead_u), 0.0004);
            let bry = brx * 1.5;
            let blx = (pa.x - bead_cx) / brx;
            let bly = (pa.y - bead_y) / bry;
            let blx_adj = blx * (1.0 + 0.80 * max(-bly, 0.0));
            let bly_adj = select(bly * 1.16, bly * 0.94, bly > 0.0);
            let bead_d = length(vec2<f32>(blx_adj, bly_adj));
            let bead_mask = 1.0 - smoothstep(0.84, 1.03, bead_d);
            let bead_a = clamp(bead_mask * bead_active * alpha_scale * 0.95, 0.0, 1.0);
            if bead_a > 0.001 {
                let bead_col = shade_head(blx, bly, h7 * 2.0 - 1.0);
                premult = premult + bead_col * bead_a * (1.0 - alpha);
                alpha = alpha + bead_a * (1.0 - alpha);
            }
        }
    }

    return vec4<f32>(premult, alpha);
}


// Landing sites where streams fall into the pool. Returns (surface
// displacement, expanding-ring highlight, submerged inflow glow).
// Each site ripples on its own period, youngest ring strongest.
fn pool_ripples(pa: vec2<f32>, t: f32, aspect: f32) -> vec3<f32> {
    var disp = 0.0;
    var ring_hl = 0.0;
    var stream_glow = 0.0;
    let pool_on = smoothstep(0.6, 2.5, t);
    if (pool_on <= 0.001) {
        return vec3<f32>(0.0);
    }
    for (var i = 0; i < 9; i = i + 1) {
        let fi = f32(i);
        let h1 = blood_hash(vec2<f32>(fi * 3.17 + 1.3, 91.7));
        let h2 = blood_hash(vec2<f32>(fi * 7.31 + 4.9, 17.3));
        let h3 = blood_hash(vec2<f32>(fi * 5.93 + 8.1, 53.9));
        let sx = (fi + 0.22 + 0.56 * h2) / 9.0 * aspect;
        let period = mix(1.7, 3.1, h3);
        let age_norm = fract((t - h1 * period) / period);
        let dx = pa.x - sx;
        let adx = abs(dx);
        let ring_wave = sin(adx * 260.0 - age_norm * 22.0);
        let ring_env = exp(-adx * 55.0) * (1.0 - age_norm)
            * smoothstep(0.0, 0.08, age_norm);
        let ring = ring_wave * ring_env;
        disp += ring * 0.0028 * pool_on;
        ring_hl += clamp(ring, 0.0, 1.0) * pool_on;
        let stream_w = mix(0.006, 0.011, h1);
        let stream = exp(-(dx * dx) / (stream_w * stream_w)) * pool_on;
        stream_glow += stream * (0.35 + 0.65 * (1.0 - age_norm));
    }
    return vec3<f32>(disp, clamp(ring_hl, 0.0, 1.0), clamp(stream_glow, 0.0, 1.0));
}

// Depth of the pool at this column (surface height above the bottom
// edge). Separate puddles appear along the bottom first; the continuous
// level then rises past them and they join into one body reaching
// ~0.25 of the height by 10 s. The surface undulates and its edge is
// broken by slow noise, so it never reads as a flat stripe.
fn pool_depth_at(pa: vec2<f32>, t: f32, aspect: f32) -> f32 {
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
    let rad = cw * mix(0.34, 0.60, h2);
    let q = clamp(1.0 - pow(abs(pa.x - cx) / max(rad, 0.001), 2.0), 0.0, 1.0);
    let appear = mix(0.5, 3.4, h3);
    let pgrow = smoothstep(appear, appear + 2.4, t);
    let rim_noise = 0.82 + 0.36 * blood_noise(vec2<f32>(pa.x * 26.0, cell * 3.7 + 11.0));
    let puddle = mix(0.020, 0.055, h4) * pgrow * pow(q, 1.35) * rim_noise;

    let und_amp = 0.0075 * smoothstep(0.003, 0.05, level);
    let und = (sin(pa.x * 11.0 + t * 1.05) * 0.55
        + sin(pa.x * 27.0 - t * 1.65 + 1.7) * 0.30
        + sin(pa.x * 53.0 + t * 2.2) * 0.15) * und_amp;
    let edge = (blood_noise(vec2<f32>(pa.x * 9.0, t * 0.08)) - 0.5)
        * 0.010 * smoothstep(0.01, 0.12, level);
    let rip_disp = pool_ripples(pa, t, aspect).x * smoothstep(0.0, 0.03, level);
    let cont = max(level + und + edge + rip_disp, 0.0);
    return max(cont, puddle);
}

// Deep glossy opaque pool: dark wine at depth, brighter crimson near
// the surface, a bright meniscus line, thin glints riding the surface
// undulation, ring highlights at the landing sites and faint inflow
// streaks sinking below the surface under each stream.
fn pool_layer(pa: vec2<f32>, t: f32, aspect: f32) -> vec4<f32> {
    let total = pool_depth_at(pa, t, aspect);
    if (total <= 0.0008) {
        return vec4<f32>(0.0);
    }
    let surf_y = 1.0 - total;
    let mask = smoothstep(surf_y - 0.0022, surf_y + 0.0022, pa.y);
    if (mask <= 0.001) {
        return vec4<f32>(0.0);
    }
    let below = max(pa.y - surf_y, 0.0);
    let dn = clamp(below / max(total, 0.001), 0.0, 1.0);

    var col = mix(
        vec3<f32>(0.42, 0.018, 0.052),
        vec3<f32>(0.26, 0.008, 0.038),
        smoothstep(0.0, 0.4, dn),
    );
    col = mix(col, vec3<f32>(0.11, 0.003, 0.022), smoothstep(0.35, 1.0, dn));

    let cloud = blood_noise(vec2<f32>(pa.x * 7.0 + 3.1, pa.y * 22.0 - t * 0.06));
    let cloud2 = blood_noise(vec2<f32>(pa.x * 23.0 - t * 0.04, pa.y * 9.0 + 7.7));
    col *= 0.82 + 0.22 * cloud + 0.12 * cloud2;

    let rip = pool_ripples(pa, t, aspect);
    let stream_glow = rip.z * exp(-below * 7.0);
    col = mix(col, vec3<f32>(0.58, 0.045, 0.075), stream_glow * 0.35);

    let ring_band = exp(-below * 38.0);
    col = mix(col, vec3<f32>(0.95, 0.30, 0.20), rip.y * ring_band * 0.45);

    let glint_wave = 0.5 + 0.5 * sin(
        pa.x * 31.0 - t * 2.1
            + 4.0 * sin(pa.x * 8.0 + t * 0.85)
            + 3.0 * blood_noise(vec2<f32>(pa.x * 4.0, 9.4)),
    );
    let glint = smoothstep(0.62, 0.97, glint_wave)
        * exp(-below * 65.0) * smoothstep(0.002, 0.02, total);
    col = mix(col, vec3<f32>(1.0, 0.62, 0.46), glint * 0.55);

    let men = exp(-below * 150.0);
    col = mix(col, vec3<f32>(0.92, 0.20, 0.15), men * 0.45);
    col = mix(col, vec3<f32>(1.0, 0.92, 0.86), pow(glint, 2.0) * 0.55);

    col = mix(col, vec3<f32>(0.05, 0.001, 0.012), smoothstep(0.75, 1.0, dn) * 0.6);

    let a = clamp(mask, 0.0, 1.0);
    return vec4<f32>(clamp(col, 0.0, 1.0) * a, a);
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

    // Broken blood staining bleeding in from the top edge.
    let top_noise = blood_noise(vec2<f32>(pa.x * 16.0, 7.31));
    let top_a = (1.0 - smoothstep(0.0, 0.09, pa.y))
        * smoothstep(0.35, 0.72, top_noise) * 0.48;
    var premult = vec3<f32>(0.32, 0.010, 0.040) * top_a;
    var alpha = top_a;

    // Fine slower rivulets behind, a wet mid layer, then the main
    // drops in front. All dense and long-lived: this is a lot of blood.
    let sec = drop_layer(pa, t, 42.0, 41.7, 1.15, 0.88, 1.0, 1.9, 0.95);
    premult = premult + sec.rgb * (1.0 - alpha);
    alpha = alpha + sec.a * (1.0 - alpha);

    let mid = drop_layer(pa, t, 28.0, 23.9, 1.30, 0.90, 1.0, 1.55, 0.92);
    premult = premult + mid.rgb * (1.0 - alpha);
    alpha = alpha + mid.a * (1.0 - alpha);

    let prim = drop_layer(pa, t, 21.0, 9.3, 1.45, 1.0, 1.0, 1.45, 0.94);
    premult = premult + prim.rgb * (1.0 - alpha);
    alpha = alpha + prim.a * (1.0 - alpha);

    // The gathering pool, in front at the bottom: streams disappear
    // into it and it buries the feet of the runnels.
    let pool = pool_layer(pa, t, aspect);
    premult = pool.rgb + premult * (1.0 - pool.a);
    alpha = alpha * (1.0 - pool.a) + pool.a;

    let out_alpha = clamp(alpha * env, 0.0, 1.0);
    if out_alpha <= 0.001 {
        return rune_from_srgb(vec4<f32>(0.0, 0.0, 0.0, 0.0));
    }
    let rgb = premult / max(alpha, 0.0001);
    return rune_from_srgb(vec4<f32>(clamp(rgb, 0.0, 1.0), out_alpha));
}
