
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

// A narrow white-hot spine, a broken sheath and a low, long bloom tail.
fn falloff(x: f32) -> f32 {
    return 1.0 / (1.0 + x * x);
}

fn plasma(d: f32, w: f32, heat: f32) -> f32 {
    let x = d / w;
    return falloff(x * 1.36) * (1.10 + 0.72 * heat)
        + falloff(x / (2.4 + 1.8 * heat)) * 0.31 * heat
        + falloff(x * 0.074) * 0.085 * heat;
}

// Angular cells keep the cost independent of the number of flying embers.
fn embers(turn: f32, r: f32, time: f32, count: f32) -> f32 {
    let lane = fract(turn) * count;
    let id = floor(lane);
    let seed = hash1(id * 4.17 + count);
    let drift = hash1(id * 7.53 + 2.9);
    let age = fract(time * (0.42 + 0.52 * drift) + seed);
    let radius = 0.372 + age * (0.034 + 0.112 * drift);
    let dx = (fract(lane) - 0.5 + 0.44 * (seed - 0.5) + 0.10 * sin(age * 7.0 + id)) * (6.2831853 * radius) / count;
    let dy = (r - radius) * (0.42 + 0.58 * seed);
    let d = length(vec2<f32>(dx, dy)) / (0.00048 + 0.0011 * seed);
    return (1.7 * falloff(d) + 0.18 * falloff(d * 0.24))
        * smoothstep(0.0, 0.09, age) * (1.0 - smoothstep(0.36, 1.0, age));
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
    let r0 = length(q);

    // Timeline: quick fade/build-in, seal at full detail near 1 s, burst at
    // ~1.6 s, everything gone before the 3 s mark.
    let fade_in = smoothstep(0.0, 0.35, t);
    let fade_out = 1.0 - smoothstep(2.55, 2.95, t);
    let global_fade = fade_in * fade_out;
    let burst_t = clamp((t - 1.55) / 1.15, 0.0, 1.0);
    let burst_ease = 1.0 - pow(1.0 - burst_t, 3.0);
    let seal_scale = mix(0.84, 1.0, smoothstep(0.0, 0.45, t)) * (1.0 + 0.18 * burst_ease);
    let seal_fade = 1.0 - 0.88 * smoothstep(1.95, 2.7, t);

    if (global_fade <= 0.0 || r0 > 0.80 || (t < 1.55 && r0 > 0.54)) {
        return vec4<f32>(0.0);
    }

    let ang = atan2(q.y, q.x);
    let qs = q / seal_scale;
    let r = length(qs);
    var gold = 0.0;
    var violet = 0.0;

    // Counterflow along the seal and fine ripples across the individual strokes.
    let wave = sin(ang * 13.0 - t * 6.4 + 1.7 * sin(ang * 5.0 + t * 2.0));
    let curl = sin(ang * 37.0 + t * 8.0 + 2.0 * wave + r * 67.0);
    let grit = sin(qs.x * 463.0 + t * 11.0 + 3.0 * curl) * sin(qs.y * 617.0 - t * 8.0);
    let heat = 0.80 + 0.31 * wave + 0.22 * curl + 0.25 * grit;
    let jitter = 0.00042 * curl + 0.00036 * grit;
    let rr = r + jitter;

    // Rotating frames, one sin/cos pair each.
    let rot_outer = t * 0.55;
    let rot_glyph = -t * 0.38;
    let rot_hex = t * 0.62;
    let rot_pent = -t * 0.88;
    let rot_sq = t * 1.15;
    let rot_oct = -t * 0.5;
    let rot_core = -t * 1.5;

    if (r < 0.46) {
        let outer = min(abs(rr - 0.375), abs(rr - 0.392) * 1.65);
        let inner = min(min(abs(rr - 0.232), abs(rr - 0.150)),
            min(abs(rr - 0.108), abs(rr - 0.062)) * 1.22);
        gold += plasma(min(outer * 0.75, inner), 0.00108, heat);

        // Braided strands detach from the two strongest orbits.
        let orbit = min(abs(rr - 0.375), abs(rr - 0.232));
        let strand = abs(orbit - abs(0.007 * wave + 0.003 * curl + jitter));
        gold += (0.66 * falloff(strand * 1350.0) + 0.20 * falloff(orbit * 45.0)) * heat * heat;
        gold *= 1.0 - smoothstep(0.42, 0.46, r);
    }

    if (r > 0.238 && r < 0.428) {
        // Dashed orbit rings (gated by angular cells, no loops).
        let rings = gold;
        let u_dash1 = fract((ang - rot_outer * 0.6) / tau);
        let gap1 = max(abs(fract(u_dash1 * 48.0) - 0.5) - 0.30, 0.0) * 0.044;
        let u_dash2 = fract((ang + rot_hex * 0.5) / tau);
        let gap2 = max(abs(fract(u_dash2 * 36.0) - 0.5) - 0.26, 0.0) * 0.044;
        let dash = min(length(vec2<f32>(rr - 0.338, gap1)), length(vec2<f32>(rr - 0.255, gap2)));
        gold += plasma(dash, 0.00086, heat) * 0.72;

        // Tick marks marching around the outer ring.
        let u_tick = fract((ang - rot_outer) / tau);
        let cell_tick = floor(u_tick * 72.0);
        let fu_tick = fract(u_tick * 72.0) - 0.5;
        let dt_tick = fu_tick * 0.0330;
        let tick_every5 = 1.0 - step(0.1, fract(cell_tick * 0.2));
        let tick_half_len = mix(0.005, 0.011, tick_every5);
        let tick_d = length(vec2<f32>(dt_tick + jitter, max(abs(rr - 0.379) - tick_half_len, 0.0)));
        gold += plasma(tick_d, 0.00078, heat) * 0.75;

        // Amethyst gems set into the outer ring, turning with it.
        let u_gem = fract((ang - rot_outer) / tau);
        let fu_gem = fract(u_gem * 8.0) - 0.5;
        let dt_gem = fu_gem * 0.296;
        let dr_gem = r - 0.378;
        let gem_d = abs(dt_gem) * 0.95 + abs(dr_gem);
        gold *= smoothstep(0.007, 0.015, gem_d);
        gold += plasma(abs(gem_d - 0.014), 0.00085, heat);
        violet += 1.52 * falloff(gem_d * 108.0) + 0.55 * falloff(gem_d * 36.0);

        // Gold bead ring between the glyphs and the hexagram.
        let u_bead = fract((ang - rot_hex * 0.5) / tau);
        let fu_bead = fract(u_bead * 24.0) - 0.5;
        let dt_bead = fu_bead * 0.0720;
        let dr_bead = r - 0.275;
        let bead_d = length(vec2<f32>(dt_bead, dr_bead));
        gold += plasma(bead_d, 0.0020, heat) * 0.94;

        // Runic glyphs in the band between the dashed rings: a stem with
        // hash-picked branches, a crossbar, feet, and an occasional dot.
        let u_glyph = fract((ang - rot_glyph) / tau);
        let cell_glyph = floor(u_glyph * 24.0);
        let fu_glyph = fract(u_glyph * 24.0) - 0.5;
        let gx = fu_glyph * 0.0838;
        let gy = r - 0.315;
        let gp = vec2<f32>(gx + jitter, gy - jitter);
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
        gd = min(gd, mix(10.0, glyph_dot_d * 0.59, step(0.80, hg)));
        let glyph = plasma(gd, 0.00142, heat);
        let purple = step(0.72, hg2);
        gold += glyph * (1.0 - purple);
        violet += glyph * purple;
        let band = smoothstep(0.238, 0.252, r) * (1.0 - smoothstep(0.4, 0.428, r));
        gold = mix(rings, gold, band);
        violet *= band;
    }

    if (r < 0.30) {
        let band_gold = gold;
        let warped = qs + vec2<f32>(jitter, 0.00044 * grit - 0.00032 * curl);
        // Geometric star polygons, each turning at its own rate.
        let p_hex = rot_cs(warped, cos(rot_hex), sin(rot_hex));
        var star_d = 10.0;
        star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.0, -0.260), vec2<f32>(0.225, 0.130)));
        star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.225, 0.130), vec2<f32>(-0.225, 0.130)));
        star_d = min(star_d, seg_dist(p_hex, vec2<f32>(-0.225, 0.130), vec2<f32>(0.0, -0.260)));
        star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.0, 0.260), vec2<f32>(-0.225, -0.130)));
        star_d = min(star_d, seg_dist(p_hex, vec2<f32>(-0.225, -0.130), vec2<f32>(0.225, -0.130)));
        star_d = min(star_d, seg_dist(p_hex, vec2<f32>(0.225, -0.130), vec2<f32>(0.0, 0.260)));

        let p_pent = rot_cs(warped, cos(rot_pent), sin(rot_pent));
        star_d = min(star_d, seg_dist(p_pent, vec2<f32>(0.0, -0.205), vec2<f32>(0.1205, 0.1659)));
        star_d = min(star_d, seg_dist(p_pent, vec2<f32>(0.1205, 0.1659), vec2<f32>(-0.1950, -0.0633)));
        star_d = min(star_d, seg_dist(p_pent, vec2<f32>(-0.1950, -0.0633), vec2<f32>(0.1950, -0.0633)));
        star_d = min(star_d, seg_dist(p_pent, vec2<f32>(0.1950, -0.0633), vec2<f32>(-0.1205, 0.1659)));
        star_d = min(star_d, seg_dist(p_pent, vec2<f32>(-0.1205, 0.1659), vec2<f32>(0.0, -0.205)));

        let p_sq = rot_cs(warped, cos(rot_sq), sin(rot_sq));
        star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.0, -0.170), vec2<f32>(0.170, 0.0)));
        star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.170, 0.0), vec2<f32>(0.0, 0.170)));
        star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.0, 0.170), vec2<f32>(-0.170, 0.0)));
        star_d = min(star_d, seg_dist(p_sq, vec2<f32>(-0.170, 0.0), vec2<f32>(0.0, -0.170)));
        star_d = min(star_d, seg_dist(p_sq, vec2<f32>(0.0, -0.170), vec2<f32>(0.0, 0.170)));
        star_d = min(star_d, seg_dist(p_sq, vec2<f32>(-0.170, 0.0), vec2<f32>(0.170, 0.0)));

        let p_oct = rot_cs(warped, cos(rot_oct), sin(rot_oct));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.145, 0.0), vec2<f32>(0.1025, 0.1025)));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.1025, 0.1025), vec2<f32>(0.0, 0.145)));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.0, 0.145), vec2<f32>(-0.1025, 0.1025)));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(-0.1025, 0.1025), vec2<f32>(-0.145, 0.0)));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(-0.145, 0.0), vec2<f32>(-0.1025, -0.1025)));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(-0.1025, -0.1025), vec2<f32>(0.0, -0.145)));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.0, -0.145), vec2<f32>(0.1025, -0.1025)));
        star_d = min(star_d, seg_dist(p_oct, vec2<f32>(0.1025, -0.1025), vec2<f32>(0.145, 0.0)));

        gold += plasma(star_d, 0.00098, heat);
        gold += 0.37 * heat * heat * falloff((star_d - 0.0036 * (1.0 + wave)) * 1540.0);

        // Centre: a four-point sparkle star over a bright pulsing core.
        let p_core_rot = rot_cs(warped, cos(rot_core), sin(rot_core));
        var sparkle_d = seg_dist(p_core_rot, vec2<f32>(0.0, -0.100), vec2<f32>(0.0, 0.100));
        sparkle_d = min(sparkle_d, seg_dist(p_core_rot, vec2<f32>(-0.100, 0.0), vec2<f32>(0.100, 0.0)));
        sparkle_d = min(sparkle_d, seg_dist(p_core_rot, vec2<f32>(-0.045, -0.045), vec2<f32>(0.045, 0.045)) * 1.4);
        sparkle_d = min(sparkle_d, seg_dist(p_core_rot, vec2<f32>(0.045, -0.045), vec2<f32>(-0.045, 0.045)) * 1.4);
        let pulse = 0.85 + 0.15 * sin(t * 3.0);
        gold += plasma(sparkle_d, 0.00148, heat) * (1.0 - smoothstep(0.018, 0.106, r));
        gold += pulse * (3.8 * falloff(rr * 76.0) + 0.38 * falloff(r * 14.0));
        let centre = 1.0 - smoothstep(0.265, 0.30, r);
        gold = mix(band_gold, gold, centre);
        violet += 0.16 * falloff((r - 0.074) * 24.0) * centre;
    }

    gold *= seal_fade;
    violet *= seal_fade;
    if (r > 0.35 && r < 0.54) {
        let twinkle = 1.0 - smoothstep(1.45, 1.9, t);
        gold += embers((ang - t * 0.34) / tau, r, t, 137.0) * twinkle;
        violet += embers((ang + t * 0.30) / tau, r, t, 53.0) * twinkle * 0.86;
    }

    // The detonation: a shockwave ring plus staggered radial spark streaks
    // in 56 seeded directions, easing outward as the seal dissolves.
    let shock_r = 0.08 + 0.40 * burst_ease;
    let shock = plasma(abs(r0 - shock_r + jitter * 3.0), 0.0016, heat) * (1.0 - burst_t);
    gold += shock * 0.68;
    violet += shock * 0.32;

    if (t > 1.55) {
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
        let trail = max(-dr_sp, 0.0);
        let spark_d = length(vec2<f32>(dt_sp + (hs3 - 0.5) * trail * 0.14,
            max(dr_sp, 0.0) + trail * (0.055 + 0.22 * pb)));
        let spark_life = smoothstep(0.0, 0.08, pb) * (1.0 - pb * 0.75);
        let spark = plasma(spark_d, 0.0010 + 0.0016 * hs3, heat) * spark_life * 1.4;
        gold += spark * (1.0 - step(0.82, hs1));
        violet += spark * step(0.82, hs1);
    }

    // Central flash at the instant of the burst.
    let flash = (1.0 - smoothstep(0.0, 0.22, r0)) * exp(-max(t - 1.55, 0.0) * 3.5)
        * step(1.55, t);
    gold += flash * 1.25;

    // Map accumulated energy once so intersecting strokes retain their colour.
    let energy = gold + violet;
    if (energy <= 0.0001) {
        return vec4<f32>(0.0);
    }
    let alpha = (1.0 - exp(-energy * 1.95)) * global_fade;
    let amber = mix(vec3<f32>(1.0, 0.36, 0.045), vec3<f32>(1.0, 0.77, 0.21), smoothstep(0.04, 0.75, energy));
    let tint = mix(amber, vec3<f32>(0.64, 0.32, 1.0), violet / energy);
    let ivory = mix(vec3<f32>(1.0, 0.985, 0.83), vec3<f32>(0.94, 0.83, 1.0), violet / energy);
    let rgb = mix(tint, ivory, smoothstep(0.64, 1.64, energy));
    return rune_from_srgb(vec4<f32>(rgb, alpha));
}

