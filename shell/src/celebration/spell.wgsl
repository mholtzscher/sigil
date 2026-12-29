// Cast a Spell: a rotating arcane seal that bursts into sparks.
// Elapsed seconds arrive in rune_param(0u); the seal is fully formed by the
// 1 s representative frame, detonates around 1.6 s, and fades out by 3 s.

fn hash1(n: f32) -> f32 {
    return fract(sin(n) * 43758.5453123);
}

fn seg_dist(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.0000001), 0.0, 1.0);
    return length(pa - ba * h);
}

fn line_glow(d: f32, w: f32) -> f32 {
    return 1.0 - smoothstep(w, w * 2.4, d);
}

fn ring_glow(r: f32, rad: f32, w: f32) -> f32 {
    return 1.0 - smoothstep(w, w * 2.0, abs(r - rad));
}

fn rot_cs(p: vec2<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = max(rune_param(0u), 0.0);
    let uv = (in.uv * u_rune.pixel_size - u_rune.layer_offset) / max(u_rune.layer_size, vec2<f32>(1.0));
    let aspect = u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0);
    var q = uv - vec2<f32>(0.5);
    q.x *= aspect;

    let tau = 6.28318530718;
    let ang = atan2(q.y, q.x);
    let r0 = length(q);

    // Timeline: quick fade/build-in, seal at full detail near 1 s, burst at
    // ~1.6 s, everything gone before the 3 s mark.
    let fade_in = smoothstep(0.0, 0.35, t);
    let fade_out = 1.0 - smoothstep(2.55, 2.95, t);
    let global_fade = fade_in * fade_out;
    let burst_t = clamp((t - 1.55) / 1.15, 0.0, 1.0);
    let burst_ease = 1.0 - pow(1.0 - burst_t, 3.0);
    let seal_scale = mix(0.84, 1.0, smoothstep(0.0, 0.45, t)) * (1.0 + 0.18 * burst_ease);
    let seal_fade = global_fade * (1.0 - 0.88 * smoothstep(1.95, 2.7, t));

    let qs = q / seal_scale;
    let r = length(qs);

    // Rotating frames, one sin/cos pair each.
    let rot_outer = t * 0.55;
    let rot_glyph = -t * 0.38;
    let rot_hex = t * 0.62;
    let rot_pent = -t * 0.88;
    let rot_sq = t * 1.15;
    let rot_oct = -t * 0.5;
    let rot_core = -t * 1.5;

    let gold = vec3<f32>(1.0, 0.76, 0.32);
    let pale_gold = vec3<f32>(1.0, 0.91, 0.64);
    let deep_gold = vec3<f32>(0.90, 0.60, 0.18);
    let amethyst = vec3<f32>(0.60, 0.36, 0.98);
    let amethyst_light = vec3<f32>(0.84, 0.66, 1.0);
    let spark_white = vec3<f32>(1.0, 0.98, 0.92);

    var acc = vec3<f32>(0.0);
    var alpha = 0.0;

    // Soft amethyst aura and inner warmth behind the seal.
    let halo = pow(max(0.0, 1.0 - r0 / 0.46), 2.0);
    let halo_a = halo * 0.16 * seal_fade;
    acc += mix(amethyst, deep_gold, 0.35) * halo_a;
    alpha += halo_a;
    let inner_glow = pow(max(0.0, 1.0 - r / 0.20), 2.0);
    let pulse = 0.85 + 0.15 * sin(t * 3.0);
    let inner_a = inner_glow * 0.22 * pulse * seal_fade;
    acc += pale_gold * inner_a;
    alpha += inner_a;

    // Nested luminous circles.
    let circ_a = ring_glow(r, 0.392, 0.0016) * 0.55
        + ring_glow(r, 0.375, 0.0032) * 0.95
        + ring_glow(r, 0.232, 0.0026) * 0.85
        + ring_glow(r, 0.150, 0.0022) * 0.8
        + ring_glow(r, 0.108, 0.0018) * 0.75
        + ring_glow(r, 0.062, 0.0018) * 0.85;
    let circ_halo = ring_glow(r, 0.378, 0.010) * 0.30 + ring_glow(r, 0.150, 0.008) * 0.18;
    let circ_total = clamp(circ_a, 0.0, 1.0) * seal_fade;
    acc += gold * circ_total;
    alpha += circ_total;
    acc += deep_gold * circ_halo * seal_fade;
    alpha += circ_halo * seal_fade * 0.7;

    // Dashed orbit rings (gated by angular cells, no loops).
    let u_dash1 = fract((ang - rot_outer * 0.6) / tau);
    let dash1_on = step(abs(fract(u_dash1 * 48.0) - 0.5), 0.30);
    let dash1 = ring_glow(r, 0.338, 0.0020) * dash1_on;
    let u_dash2 = fract((ang + rot_hex * 0.5) / tau);
    let dash2_on = step(abs(fract(u_dash2 * 36.0) - 0.5), 0.26);
    let dash2 = ring_glow(r, 0.255, 0.0018) * dash2_on;
    let dash_total = clamp(dash1 * 0.8 + dash2 * 0.7, 0.0, 1.0) * seal_fade;
    acc += pale_gold * dash_total;
    alpha += dash_total;

    // Tick marks marching around the outer ring.
    let u_tick = fract((ang - rot_outer) / tau);
    let cell_tick = floor(u_tick * 72.0);
    let fu_tick = fract(u_tick * 72.0) - 0.5;
    let dt_tick = fu_tick * 0.0330;
    let tick_every5 = 1.0 - step(0.1, fract(cell_tick * 0.2));
    let tick_half_len = mix(0.005, 0.011, tick_every5);
    let tick_rect = max(abs(dt_tick) - 0.0011, abs(r - 0.379) - tick_half_len);
    let tick_a = (1.0 - smoothstep(0.0, 0.0018, tick_rect)) * seal_fade;
    acc += gold * tick_a * 0.8;
    alpha += tick_a * 0.8;

    // Amethyst gems set into the outer ring, turning with it.
    let u_gem = fract((ang - rot_outer) / tau);
    let fu_gem = fract(u_gem * 8.0) - 0.5;
    let dt_gem = fu_gem * 0.296;
    let dr_gem = r - 0.378;
    let gem_d = abs(dt_gem) * 0.95 + abs(dr_gem);
    let gem_a = (1.0 - smoothstep(0.010, 0.016, gem_d)) * seal_fade;
    let gem_core_a = (1.0 - smoothstep(0.0, 0.0075, gem_d)) * seal_fade;
    let gem_edge = smoothstep(0.011, 0.014, gem_d) * (1.0 - smoothstep(0.015, 0.019, gem_d));
    acc += amethyst * gem_a * 0.85;
    alpha += gem_a * 0.85;
    acc += amethyst_light * gem_core_a * 0.5;
    alpha += gem_core_a * 0.5;
    acc += gold * gem_edge * seal_fade * 0.8;
    alpha += gem_edge * seal_fade * 0.8;

    // Gold bead ring between the glyphs and the hexagram.
    let u_bead = fract((ang - rot_hex * 0.5) / tau);
    let fu_bead = fract(u_bead * 24.0) - 0.5;
    let dt_bead = fu_bead * 0.0720;
    let dr_bead = r - 0.275;
    let bead_d = length(vec2<f32>(dt_bead, dr_bead));
    let bead_a = (1.0 - smoothstep(0.0028, 0.0068, bead_d)) * seal_fade;
    acc += pale_gold * bead_a * 0.9;
    alpha += bead_a * 0.9;

    // Runic glyphs in the band between the dashed rings: a stem with
    // hash-picked branches, a crossbar, feet, and an occasional dot.
    let u_glyph = fract((ang - rot_glyph) / tau);
    let cell_glyph = floor(u_glyph * 24.0);
    let fu_glyph = fract(u_glyph * 24.0) - 0.5;
    let gx = fu_glyph * 0.0838;
    let gy = r - 0.315;
    let gp = vec2<f32>(gx, gy);
    let hg = hash1(cell_glyph * 12.9898 + 3.7);
    let hg2 = hash1(cell_glyph * 78.233 + 9.1);
    var gd = 10.0;
    gd = min(gd, seg_dist(gp, vec2<f32>(0.0, -0.016), vec2<f32>(0.0, 0.016)));
    let g_branch_top = step(0.30, hg);
    let g_branch_mid = step(0.55, hg);
    let g_cross = step(0.45, hg2);
    let g_feet = step(0.65, hg2);
    gd = min(gd, mix(10.0, seg_dist(gp, vec2<f32>(0.0, 0.007), vec2<f32>(-0.024, 0.019)), g_branch_top));
    gd = min(gd, mix(10.0, seg_dist(gp, vec2<f32>(0.0, 0.007), vec2<f32>(0.024, 0.019)), g_branch_mid));
    gd = min(gd, mix(10.0, seg_dist(gp, vec2<f32>(0.0, -0.001), vec2<f32>(0.026, 0.010)), g_branch_mid));
    gd = min(gd, mix(10.0, seg_dist(gp, vec2<f32>(-0.026, -0.005), vec2<f32>(0.026, -0.005)), g_cross));
    gd = min(gd, mix(10.0, seg_dist(gp, vec2<f32>(0.0, -0.009), vec2<f32>(-0.022, -0.019)), g_feet));
    gd = min(gd, mix(10.0, seg_dist(gp, vec2<f32>(0.0, -0.009), vec2<f32>(0.022, -0.019)), g_branch_top));
    let glyph_dot_d = length(gp - vec2<f32>(0.024, -0.013));
    let glyph_dot = (1.0 - smoothstep(0.0022, 0.0042, glyph_dot_d)) * step(0.80, hg);
    let glyph_a = clamp(line_glow(gd, 0.0016) + glyph_dot, 0.0, 1.0) * seal_fade;
    let glyph_ameth = step(0.72, hg2);
    let glyph_gold_a = glyph_a * (1.0 - glyph_ameth) * 0.95;
    let glyph_ameth_a = glyph_a * glyph_ameth * 0.95;
    acc += gold * glyph_gold_a;
    alpha += glyph_gold_a;
    acc += amethyst_light * glyph_ameth_a;
    alpha += glyph_ameth_a;

    // Geometric star polygons, each turning at its own rate.
    let p_hex = rot_cs(qs, cos(rot_hex), sin(rot_hex));
    var star_d = 10.0;
    star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.0, -0.260), vec2<f32>(0.225, 0.130)));
    star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.225, 0.130), vec2<f32>(-0.225, 0.130)));
    star_d = min(star_d, seg_dist(p_hex, vec2<f32>(-0.225, 0.130), vec2<f32>(0.0, -0.260)));
    star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.0, 0.260), vec2<f32>(-0.225, -0.130)));
    star_d = min(star_d, seg_dist(p_hex, vec2<f32>(-0.225, -0.130), vec2<f32>(0.225, -0.130)));
    star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.225, -0.130), vec2<f32>(0.0, 0.260)));

    let p_pent = rot_cs(qs, cos(rot_pent), sin(rot_pent));
    star_d = min(star_d, seg_dist(p_pent, vec2<f32>(0.0, -0.205), vec2<f32>(0.1205, 0.1659)));
    star_d = min(star_d, seg_dist(p_pent, vec2<f32>(0.1205, 0.1659), vec2<f32>(-0.1950, -0.0633)));
    star_d = min(star_d, seg_dist(p_pent, vec2<f32>(-0.1950, -0.0633), vec2<f32>(0.1950, -0.0633)));
    star_d = min(star_d, seg_dist(p_pent, vec2<f32>(0.1950, -0.0633), vec2<f32>(-0.1205, 0.1659)));
    star_d = min(star_d, seg_dist(p_pent, vec2<f32>(-0.1205, 0.1659), vec2<f32>(0.0, -0.205)));

    let p_sq = rot_cs(qs, cos(rot_sq), sin(rot_sq));
    star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.0, -0.170), vec2<f32>(0.170, 0.0)));
    star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.170, 0.0), vec2<f32>(0.0, 0.170)));
    star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.0, 0.170), vec2<f32>(-0.170, 0.0)));
    star_d = min(star_d, seg_dist(p_sq, vec2<f32>(-0.170, 0.0), vec2<f32>(0.0, -0.170)));
    star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.0, -0.170), vec2<f32>(0.0, 0.170)));
    star_d = min(star_d, seg_dist(p_sq, vec2<f32>(-0.170, 0.0), vec2<f32>(0.170, 0.0)));

    let p_oct = rot_cs(qs, cos(rot_oct), sin(rot_oct));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.145, 0.0), vec2<f32>(0.1025, 0.1025)));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.1025, 0.1025), vec2<f32>(0.0, 0.145)));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.0, 0.145), vec2<f32>(-0.1025, 0.1025)));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(-0.1025, 0.1025), vec2<f32>(-0.145, 0.0)));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(-0.145, 0.0), vec2<f32>(-0.1025, -0.1025)));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(-0.1025, -0.1025), vec2<f32>(0.0, -0.145)));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.0, -0.145), vec2<f32>(0.1025, -0.1025)));
    star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.1025, -0.1025), vec2<f32>(0.145, 0.0)));

    let star_core = line_glow(star_d, 0.0016);
    let star_halo = line_glow(star_d, 0.0065);
    let star_a = clamp(star_core + star_halo * 0.35, 0.0, 1.0) * seal_fade;
    acc += mix(pale_gold, gold, 0.45) * star_a;
    alpha += star_a;

    // Centre: a four-point sparkle star over a bright pulsing core.
    let p_core_rot = rot_cs(qs, cos(rot_core), sin(rot_core));
    var sparkle_d = seg_dist(p_core_rot, vec2<f32>(0.0, -0.100), vec2<f32>(0.0, 0.100));
    sparkle_d = min(sparkle_d, seg_dist(p_core_rot, vec2<f32>(-0.100, 0.0), vec2<f32>(0.100, 0.0)));
    sparkle_d = min(sparkle_d, seg_dist(p_core_rot, vec2<f32>(-0.045, -0.045), vec2<f32>(0.045, 0.045)) * 1.4);
    sparkle_d = min(sparkle_d, seg_dist(p_core_rot, vec2<f32>(0.045, -0.045), vec2<f32>(-0.045, 0.045)) * 1.4);
    let sparkle_a = line_glow(sparkle_d, 0.0022) * seal_fade;
    acc += pale_gold * sparkle_a;
    alpha += sparkle_a;
    let core_disc = (1.0 - smoothstep(0.034, 0.046, r)) * (0.8 + 0.2 * pulse) * seal_fade;
    acc += mix(spark_white, pale_gold, 0.5) * core_disc;
    alpha += core_disc;

    // Gentle ambient twinkles hovering just outside the seal before the burst.
    let u_tw = fract((ang + t * 0.30) / tau);
    let cell_tw = floor(u_tw * 18.0);
    let fu_tw = fract(u_tw * 18.0) - 0.5;
    let dt_tw = fu_tw * 0.144;
    let dr_tw = r0 - 0.435;
    let tw_d = length(vec2<f32>(dt_tw, dr_tw));
    let tw_phase = 0.5 + 0.5 * sin(t * 2.6 + hash1(cell_tw * 3.17) * 6.2831);
    let tw_a = (1.0 - smoothstep(0.002, 0.007, tw_d)) * tw_phase * global_fade
        * (1.0 - smoothstep(1.45, 1.9, t));
    acc += amethyst_light * tw_a * 0.7;
    alpha += tw_a * 0.7;

    // The detonation: a shockwave ring plus staggered radial spark streaks
    // in 56 seeded directions, easing outward as the seal dissolves.
    let shock_r = 0.08 + 0.40 * burst_ease;
    let shock_a = ring_glow(r0, shock_r, 0.006) * (1.0 - burst_t) * global_fade;
    acc += mix(pale_gold, amethyst_light, 0.35) * shock_a;
    alpha += shock_a;

    let u_sp = fract((ang - t * 0.12) / tau);
    let cell_sp = floor(u_sp * 56.0);
    let fu_sp = fract(u_sp * 56.0) - 0.5;
    let hs1 = hash1(cell_sp * 5.3997 + 1.3);
    let hs2 = hash1(cell_sp * 9.8141 + 4.9);
    let hs3 = hash1(cell_sp * 2.7137 + 8.2);
    let pb = clamp((t - 1.55 - hs2 * 0.45) / 1.0, 0.0, 1.0);
    let pe = 1.0 - pow(1.0 - pb, 3.0);
    let spark_r = 0.05 + hs2 * 0.16 + (0.20 + hs1 * 0.34) * pe;
    let dt_sp = fu_sp * (tau * max(r0, 0.06) / 56.0);
    let dr_sp = r0 - spark_r;
    let spark_d = length(vec2<f32>(dt_sp, dr_sp * 0.38));
    let spark_shape = 1.0 - smoothstep(0.0035, 0.0115, spark_d);
    let spark_life = smoothstep(0.0, 0.08, pb) * (1.0 - pb * 0.75) * global_fade;
    let spark_a = spark_shape * spark_life * (0.45 + 0.55 * hs3);
    let spark_tint = mix(gold, spark_white, step(0.55, hs3));
    let spark_tint2 = mix(spark_tint, amethyst_light, step(0.82, hs1) * 0.8);
    acc += spark_tint2 * spark_a;
    alpha += spark_a;

    // Central flash at the instant of the burst.
    let flash = (1.0 - smoothstep(0.0, 0.22, r0)) * exp(-max(t - 1.55, 0.0) * 3.5)
        * step(1.55, t) * global_fade;
    acc += spark_white * flash * 0.8;
    alpha += flash * 0.8;

    alpha = clamp(alpha, 0.0, 1.0);
    if (alpha <= 0.0001) {
        return vec4<f32>(0.0);
    }
    let straight_rgb = clamp(acc / alpha, vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(straight_rgb, alpha));
}
