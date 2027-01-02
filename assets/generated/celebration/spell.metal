#include <metal_stdlib>
using namespace metal;

struct RuneShaderUniforms {
    float2 pixel_size;
    float2 layer_offset;
    float2 layer_size;
    float elapsed;
    float pad;
};

struct RuneShaderIn {
    float4 pos [[position]];
    float2 uv [[user(locn0)]];
};

float rune_param(uint index, constant RuneShaderUniforms& u_rune) {
    return u_rune.elapsed;
}

float4 rune_from_srgb(float4 c) {
    return float4(clamp(c.rgb, float3(0.0f), float3(1.0f)), clamp(c.a, 0.0f, 1.0f));
}

float hash1(float n) {
    return fract((sin(n) * 43758.5453123f));
}

float seg_dist(float2 p, float2 a, float2 b) {
    const auto pa = (p - a);
    const auto ba = (b - a);
    const auto h = clamp((dot(pa, ba) / max(dot(ba, ba), 0.0000001f)), 0.0f, 1.0f);
    return length((pa - (ba * h)));
}

float falloff(float x) {
    return (1.0f / (1.0f + (x * x)));
}

float plasma(float d, float w, float heat) {
    const auto x = (d / w);
    return falloff(x * 1.36f) * (1.10f + 0.72f * heat)
        + falloff(x / (2.4f + 1.8f * heat)) * 0.31f * heat
        + falloff(x * 0.074f) * 0.085f * heat;
}

float embers(float turn, float r, float time, float count) {
    const auto lane = (fract(turn) * count);
    const auto id = floor(lane);
    const auto seed = hash1(((id * 4.17f) + count));
    const auto drift = hash1(((id * 7.53f) + 2.9f));
    const auto age = fract(((time * (0.42f + (0.52f * drift))) + seed));
    const auto radius = (0.372f + (age * (0.034f + (0.112f * drift))));
    const auto dx = (((((fract(lane) - 0.5f) + (0.44f * (seed - 0.5f))) + (0.1f * sin(((age * 7.0f) + id)))) * (6.2831853f * radius)) / count);
    const auto dy = ((r - radius) * (0.42f + (0.58f * seed)));
    const auto d = (length(float2(dx, dy)) / (0.00048f + (0.0011f * seed)));
    return ((((1.7f * falloff(d)) + (0.18f * falloff((d * 0.24f)))) * smoothstep(0.0f, 0.09f, age)) * (1.0f - smoothstep(0.36f, 1.0f, age)));
}

float2 rot_cs(float2 p, float c, float s) {
    return float2(((p.x * c) - (p.y * s)), ((p.x * s) + (p.y * c)));
}

vertex RuneShaderIn vs_main(uint vi [[vertex_id]], constant RuneShaderUniforms& u_rune [[buffer(0)]]) {
    auto p = float2((-1.0f), (-1.0f));
    if ((vi == 1u)) {
        p = float2(3.0f, (-1.0f));
    } else {
        if ((vi == 2u)) {
            p = float2((-1.0f), 3.0f);
        }
    }
    RuneShaderIn out = {};
    out.pos = float4(p, 0.0f, 1.0f);
    out.uv = float2(((p.x + 1.0f) * 0.5f), ((1.0f - p.y) * 0.5f));
    return out;
}

fragment float4 fs_main(RuneShaderIn in [[stage_in]], constant RuneShaderUniforms& u_rune [[buffer(0)]]) {
    const auto t = max(rune_param(0u, u_rune), 0.0f);
    const auto uv = (((in.uv * u_rune.pixel_size) - u_rune.layer_offset) / max(u_rune.layer_size, float2(1.0f)));
    const auto aspect = (u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0f));
    auto q = (uv - float2(0.5f));
    q.x *= aspect;
    const auto tau = 6.28318530718f;
    const auto r0 = length(q);
    const auto fade_in = smoothstep(0.0f, 0.35f, t);
    const auto fade_out = (1.0f - smoothstep(2.55f, 2.95f, t));
    const auto global_fade = (fade_in * fade_out);
    const auto burst_t = clamp(((t - 1.55f) / 1.15f), 0.0f, 1.0f);
    const auto burst_ease = (1.0f - pow((1.0f - burst_t), 3.0f));
    const auto seal_scale = (mix(0.84f, 1.0f, smoothstep(0.0f, 0.45f, t)) * (1.0f + (0.18f * burst_ease)));
    const auto seal_fade = (1.0f - (0.88f * smoothstep(1.95f, 2.7f, t)));
    if ((((global_fade <= 0.0f) || (r0 > 0.8f)) || ((t < 1.55f) && (r0 > 0.54f)))) {
        return float4(0.0f);
    }
    const auto ang = atan2(q.y, q.x);
    const auto qs = (q / seal_scale);
    const auto r = length(qs);
    auto gold = 0.0f;
    auto violet = 0.0f;
    const auto wave = sin((((ang * 13.0f) - (t * 6.4f)) + (1.7f * sin(((ang * 5.0f) + (t * 2.0f))))));
    const auto curl = sin(((((ang * 37.0f) + (t * 8.0f)) + (2.0f * wave)) + (r * 67.0f)));
    const auto grit = (sin((((qs.x * 463.0f) + (t * 11.0f)) + (3.0f * curl))) * sin(((qs.y * 617.0f) - (t * 8.0f))));
    const auto heat = (((0.8f + (0.31f * wave)) + (0.22f * curl)) + (0.25f * grit));
    const auto jitter = ((0.00042f * curl) + (0.00036f * grit));
    const auto rr = (r + jitter);
    const auto rot_outer = (t * 0.55f);
    const auto rot_glyph = ((-t) * 0.38f);
    const auto rot_hex = (t * 0.62f);
    const auto rot_pent = ((-t) * 0.88f);
    const auto rot_sq = (t * 1.15f);
    const auto rot_oct = ((-t) * 0.5f);
    const auto rot_core = ((-t) * 1.5f);
    if ((r < 0.46f)) {
        const auto outer = min(abs((rr - 0.375f)), (abs((rr - 0.392f)) * 1.65f));
        const auto inner = min(min(abs((rr - 0.232f)), abs((rr - 0.15f))), (min(abs((rr - 0.108f)), abs((rr - 0.062f))) * 1.22f));
        gold += plasma(min((outer * 0.75f), inner), 0.00108f, heat);
        const auto orbit = min(abs((rr - 0.375f)), abs((rr - 0.232f)));
        const auto strand = abs((orbit - abs((((0.007f * wave) + (0.003f * curl)) + jitter))));
        gold += ((((0.66f * falloff((strand * 1350.0f))) + (0.2f * falloff((orbit * 45.0f)))) * heat) * heat);
        gold *= (1.0f - smoothstep(0.42f, 0.46f, r));
    }
    if (((r > 0.238f) && (r < 0.428f))) {
        const auto rings = gold;
        const auto u_dash1 = fract(((ang - (rot_outer * 0.6f)) / tau));
        const auto gap1 = (max((abs((fract((u_dash1 * 48.0f)) - 0.5f)) - 0.3f), 0.0f) * 0.044f);
        const auto u_dash2 = fract(((ang + (rot_hex * 0.5f)) / tau));
        const auto gap2 = (max((abs((fract((u_dash2 * 36.0f)) - 0.5f)) - 0.26f), 0.0f) * 0.044f);
        const auto dash = min(length(float2((rr - 0.338f), gap1)), length(float2((rr - 0.255f), gap2)));
        gold += (plasma(dash, 0.00086f, heat) * 0.72f);
        const auto u_tick = fract(((ang - rot_outer) / tau));
        const auto cell_tick = floor((u_tick * 72.0f));
        const auto fu_tick = (fract((u_tick * 72.0f)) - 0.5f);
        const auto dt_tick = (fu_tick * 0.033f);
        const auto tick_every5 = (1.0f - step(0.1f, fract((cell_tick * 0.2f))));
        const auto tick_half_len = mix(0.005f, 0.011f, tick_every5);
        const auto tick_d = length(float2((dt_tick + jitter), max((abs((rr - 0.379f)) - tick_half_len), 0.0f)));
        gold += (plasma(tick_d, 0.00078f, heat) * 0.75f);
        const auto u_gem = fract(((ang - rot_outer) / tau));
        const auto fu_gem = (fract((u_gem * 8.0f)) - 0.5f);
        const auto dt_gem = (fu_gem * 0.296f);
        const auto dr_gem = (r - 0.378f);
        const auto gem_d = ((abs(dt_gem) * 0.95f) + abs(dr_gem));
        gold *= smoothstep(0.007f, 0.015f, gem_d);
        gold += plasma(abs((gem_d - 0.014f)), 0.00085f, heat);
        violet += ((1.52f * falloff((gem_d * 108.0f))) + (0.55f * falloff((gem_d * 36.0f))));
        const auto u_bead = fract(((ang - (rot_hex * 0.5f)) / tau));
        const auto fu_bead = (fract((u_bead * 24.0f)) - 0.5f);
        const auto dt_bead = (fu_bead * 0.072f);
        const auto dr_bead = (r - 0.275f);
        const auto bead_d = length(float2(dt_bead, dr_bead));
        gold += (plasma(bead_d, 0.002f, heat) * 0.94f);
        const auto u_glyph = fract(((ang - rot_glyph) / tau));
        const auto cell_glyph = floor((u_glyph * 24.0f));
        const auto fu_glyph = (fract((u_glyph * 24.0f)) - 0.5f);
        const auto gx = (fu_glyph * 0.0838f);
        const auto gy = (r - 0.315f);
        const auto gp = float2((gx + jitter), (gy - jitter));
        const auto hg = hash1(((cell_glyph * 12.9898f) + 3.7f));
        const auto hg2 = hash1(((cell_glyph * 78.233f) + 9.1f));
        auto gd = 10.0f;
        gd = min(gd, seg_dist(gp, float2(0.0f, (-0.016f)), float2(0.0f, 0.016f)));
        const auto g_branch_top = step(0.3f, hg);
        const auto g_branch_mid = step(0.55f, hg);
        const auto g_cross = step(0.45f, hg2);
        const auto g_feet = step(0.65f, hg2);
        gd = min(gd, mix(10.0f, seg_dist(gp, float2(0.0f, 0.007f), float2((-0.024f), 0.019f)), g_branch_top));
        gd = min(gd, mix(10.0f, seg_dist(gp, float2(0.0f, 0.007f), float2(0.024f, 0.019f)), g_branch_mid));
        gd = min(gd, mix(10.0f, seg_dist(gp, float2(0.0f, (-0.001f)), float2(0.026f, 0.01f)), g_branch_mid));
        gd = min(gd, mix(10.0f, seg_dist(gp, float2((-0.026f), (-0.005f)), float2(0.026f, (-0.005f))), g_cross));
        gd = min(gd, mix(10.0f, seg_dist(gp, float2(0.0f, (-0.009f)), float2((-0.022f), (-0.019f))), g_feet));
        gd = min(gd, mix(10.0f, seg_dist(gp, float2(0.0f, (-0.009f)), float2(0.022f, (-0.019f))), g_branch_top));
        const auto glyph_dot_d = length((gp - float2(0.024f, (-0.013f))));
        gd = min(gd, mix(10.0f, (glyph_dot_d * 0.59f), step(0.8f, hg)));
        const auto glyph = plasma(gd, 0.00142f, heat);
        const auto purple = step(0.72f, hg2);
        gold += (glyph * (1.0f - purple));
        violet += (glyph * purple);
        const auto band = (smoothstep(0.238f, 0.252f, r) * (1.0f - smoothstep(0.4f, 0.428f, r)));
        gold = mix(rings, gold, band);
        violet *= band;
    }
    if ((r < 0.3f)) {
        const auto band_gold = gold;
        const auto warped = (qs + float2(jitter, ((0.00044f * grit) - (0.00032f * curl))));
        const auto p_hex = rot_cs(warped, cos(rot_hex), sin(rot_hex));
        auto star_d = 10.0f;
        star_d = min(star_d, seg_dist(p_hex, float2(0.0f, (-0.26f)), float2(0.225f, 0.13f)));
        star_d = min(star_d, seg_dist(p_hex, float2(0.225f, 0.13f), float2((-0.225f), 0.13f)));
        star_d = min(star_d, seg_dist(p_hex, float2((-0.225f), 0.13f), float2(0.0f, (-0.26f))));
        star_d = min(star_d, seg_dist(p_hex, float2(0.0f, 0.26f), float2((-0.225f), (-0.13f))));
        star_d = min(star_d, seg_dist(p_hex, float2((-0.225f), (-0.13f)), float2(0.225f, (-0.13f))));
        star_d = min(star_d, seg_dist(p_hex, float2(0.225f, (-0.13f)), float2(0.0f, 0.26f)));
        const auto p_pent = rot_cs(warped, cos(rot_pent), sin(rot_pent));
        star_d = min(star_d, seg_dist(p_pent, float2(0.0f, (-0.205f)), float2(0.1205f, 0.1659f)));
        star_d = min(star_d, seg_dist(p_pent, float2(0.1205f, 0.1659f), float2((-0.195f), (-0.0633f))));
        star_d = min(star_d, seg_dist(p_pent, float2((-0.195f), (-0.0633f)), float2(0.195f, (-0.0633f))));
        star_d = min(star_d, seg_dist(p_pent, float2(0.195f, (-0.0633f)), float2((-0.1205f), 0.1659f)));
        star_d = min(star_d, seg_dist(p_pent, float2((-0.1205f), 0.1659f), float2(0.0f, (-0.205f))));
        const auto p_sq = rot_cs(warped, cos(rot_sq), sin(rot_sq));
        star_d = min(star_d, seg_dist(p_sq, float2(0.0f, (-0.17f)), float2(0.17f, 0.0f)));
        star_d = min(star_d, seg_dist(p_sq, float2(0.17f, 0.0f), float2(0.0f, 0.17f)));
        star_d = min(star_d, seg_dist(p_sq, float2(0.0f, 0.17f), float2((-0.17f), 0.0f)));
        star_d = min(star_d, seg_dist(p_sq, float2((-0.17f), 0.0f), float2(0.0f, (-0.17f))));
        star_d = min(star_d, seg_dist(p_sq, float2(0.0f, (-0.17f)), float2(0.0f, 0.17f)));
        star_d = min(star_d, seg_dist(p_sq, float2((-0.17f), 0.0f), float2(0.17f, 0.0f)));
        const auto p_oct = rot_cs(warped, cos(rot_oct), sin(rot_oct));
        star_d = min(star_d, seg_dist(p_oct, float2(0.145f, 0.0f), float2(0.1025f, 0.1025f)));
        star_d = min(star_d, seg_dist(p_oct, float2(0.1025f, 0.1025f), float2(0.0f, 0.145f)));
        star_d = min(star_d, seg_dist(p_oct, float2(0.0f, 0.145f), float2((-0.1025f), 0.1025f)));
        star_d = min(star_d, seg_dist(p_oct, float2((-0.1025f), 0.1025f), float2((-0.145f), 0.0f)));
        star_d = min(star_d, seg_dist(p_oct, float2((-0.145f), 0.0f), float2((-0.1025f), (-0.1025f))));
        star_d = min(star_d, seg_dist(p_oct, float2((-0.1025f), (-0.1025f)), float2(0.0f, (-0.145f))));
        star_d = min(star_d, seg_dist(p_oct, float2(0.0f, (-0.145f)), float2(0.1025f, (-0.1025f))));
        star_d = min(star_d, seg_dist(p_oct, float2(0.1025f, (-0.1025f)), float2(0.145f, 0.0f)));
        gold += plasma(star_d, 0.00098f, heat);
        gold += (((0.37f * heat) * heat) * falloff(((star_d - (0.0036f * (1.0f + wave))) * 1540.0f)));
        const auto p_core_rot = rot_cs(warped, cos(rot_core), sin(rot_core));
        auto sparkle_d = seg_dist(p_core_rot, float2(0.0f, (-0.1f)), float2(0.0f, 0.1f));
        sparkle_d = min(sparkle_d, seg_dist(p_core_rot, float2((-0.1f), 0.0f), float2(0.1f, 0.0f)));
        sparkle_d = min(sparkle_d, (seg_dist(p_core_rot, float2((-0.045f), (-0.045f)), float2(0.045f, 0.045f)) * 1.4f));
        sparkle_d = min(sparkle_d, (seg_dist(p_core_rot, float2(0.045f, (-0.045f)), float2((-0.045f), 0.045f)) * 1.4f));
        const auto pulse = (0.85f + (0.15f * sin((t * 3.0f))));
        gold += (plasma(sparkle_d, 0.00148f, heat) * (1.0f - smoothstep(0.018f, 0.106f, r)));
        gold += (pulse * ((3.8f * falloff((rr * 76.0f))) + (0.38f * falloff((r * 14.0f)))));
        const auto centre = (1.0f - smoothstep(0.265f, 0.3f, r));
        gold = mix(band_gold, gold, centre);
        violet += ((0.16f * falloff(((r - 0.074f) * 24.0f))) * centre);
    }
    gold *= seal_fade;
    violet *= seal_fade;
    if (((r > 0.35f) && (r < 0.54f))) {
        const auto twinkle = (1.0f - smoothstep(1.45f, 1.9f, t));
        gold += (embers(((ang - (t * 0.34f)) / tau), r, t, 137.0f) * twinkle);
        violet += ((embers(((ang + (t * 0.3f)) / tau), r, t, 53.0f) * twinkle) * 0.86f);
    }
    const auto shock_r = (0.08f + (0.4f * burst_ease));
    const auto shock = (plasma(abs(((r0 - shock_r) + (jitter * 3.0f))), 0.0016f, heat) * (1.0f - burst_t));
    gold += (shock * 0.68f);
    violet += (shock * 0.32f);
    if ((t > 1.55f)) {
        const auto u_sp = fract(((ang - (t * 0.12f)) / tau));
        const auto cell_sp = floor((u_sp * 56.0f));
        const auto fu_sp = (fract((u_sp * 56.0f)) - 0.5f);
        const auto hs1 = hash1(((cell_sp * 5.3997f) + 1.3f));
        const auto hs2 = hash1(((cell_sp * 9.8141f) + 4.9f));
        const auto hs3 = hash1(((cell_sp * 2.7137f) + 8.2f));
        const auto pb = clamp((((t - 1.55f) - (hs2 * 0.45f)) / 1.0f), 0.0f, 1.0f);
        const auto pe = (1.0f - pow((1.0f - pb), 3.0f));
        const auto spark_r = ((0.05f + (hs2 * 0.16f)) + ((0.2f + (hs1 * 0.34f)) * pe));
        const auto dt_sp = (fu_sp * ((tau * max(r0, 0.06f)) / 56.0f));
        const auto dr_sp = (r0 - spark_r);
        const auto trail = max((-dr_sp), 0.0f);
        const auto spark_d = length(float2((dt_sp + (((hs3 - 0.5f) * trail) * 0.14f)), (max(dr_sp, 0.0f) + (trail * (0.055f + (0.22f * pb))))));
        const auto spark_life = (smoothstep(0.0f, 0.08f, pb) * (1.0f - (pb * 0.75f)));
        const auto spark = ((plasma(spark_d, (0.001f + (0.0016f * hs3)), heat) * spark_life) * 1.4f);
        gold += (spark * (1.0f - step(0.82f, hs1)));
        violet += (spark * step(0.82f, hs1));
    }
    const auto flash = (((1.0f - smoothstep(0.0f, 0.22f, r0)) * exp(((-max((t - 1.55f), 0.0f)) * 3.5f))) * step(1.55f, t));
    gold += (flash * 1.25f);
    const auto energy = (gold + violet);
    if ((energy <= 0.0001f)) {
        return float4(0.0f);
    }
    const auto alpha = ((1.0f - exp(((-energy) * 1.95f))) * global_fade);
    const auto amber = mix(float3(1.0f, 0.36f, 0.045f), float3(1.0f, 0.77f, 0.21f), smoothstep(0.04f, 0.75f, energy));
    const auto tint = mix(amber, float3(0.64f, 0.32f, 1.0f), (violet / energy));
    const auto ivory = mix(float3(1.0f, 0.985f, 0.83f), float3(0.94f, 0.83f, 1.0f), (violet / energy));
    const auto rgb = mix(tint, ivory, smoothstep(0.64f, 1.64f, energy));
    return rune_from_srgb(float4(rgb, alpha));
}

