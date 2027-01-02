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

float3 snow_random(float2 cell, float seed) {
    const auto p = fract((float3(cell.x, cell.y, seed) * float3(0.1031f, 0.103f, 0.0973f)));
    const auto q = (p + float3(dot(p, (p.yzx + float3(33.33f)))));
    return fract(((q.xxy + q.yzz) * q.zyx));
}

float snow_layer(float2 pos, float t, float cells, float speed, float seed, float size, float blur) {
    const auto wind = ((0.17f * t) + (0.27f * sin((((1.24f * t) - (pos.y * 3.2f)) + (speed * 4.0f)))));
    const auto y = (((pos.y - (speed * t)) * cells) + seed);
    const auto row = floor(y);
    const auto x = ((((pos.x - (speed * wind)) * cells) + (row * 0.618f)) + seed);
    const auto id = float2(floor(x), row);
    const auto r = snow_random(id, seed);
    if ((r.z < 0.17f)) {
        return 0.0f;
    }
    const auto delta = (fract(float2(x, y)) - (float2(0.25f) + (r.xy * 0.5f)));
    if ((max(abs(delta.x), abs(delta.y)) > 0.25f)) {
        return 0.0f;
    }
    const auto grain = snow_random(id.yx, (seed + 8.21f));
    const auto phase = ((grain.x * 6.283185f) + (t * (0.96f + (grain.y * 1.13f))));
    const auto drift = float2((0.08f * sin(phase)), (0.045f * cos((phase * 1.34f))));
    const auto radius = (size * (0.55f + (0.65f * grain.z)));
    const auto d = ((delta - drift) / radius);
    if ((dot(d, d) > 3.61f)) {
        return 0.0f;
    }
    const auto spin = (((r.x * 6.283185f) + ((t * (grain.y - 0.5f)) * 2.6f)) + (0.38f * sin(phase)));
    const auto c = cos(spin);
    const auto s = sin(spin);
    const auto face = abs(cos(((phase * 0.83f) + (r.y * 4.0f))));
    const auto q = float2(((d.x * c) - (d.y * s)), (((d.x * s) + (d.y * c)) / (0.51f + (0.49f * face))));
    const auto core = (length(q) - 0.63f);
    const auto tip = (length((q - float2(0.61f, (grain.y - 0.5f)))) - (0.23f + (0.22f * r.z)));
    const auto tail = (length((q + float2(0.56f, (r.x - 0.5f)))) - (0.24f + (0.21f * grain.x)));
    const auto bud = (length((q - float2((r.y - 0.5f), 0.55f))) - 0.32f);
    const auto cluster = min(min(core, tip), min(tail, bud));
    const auto softness = clamp((blur + (0.22f * (grain.x - 0.5f))), 0.0f, 1.0f);
    // Fold into a sixty-degree sector around the closest crystal arm.
    const auto a = abs(q);
    const auto arm = max(a.x, dot(a, float2(0.5f, 0.8660254f)));
    const auto side = min(a.y, abs(0.8660254f * a.x - 0.5f * a.y));
    const auto stem = max(side - 0.105f, arm - 1.07f);
    const auto twig = max(abs(arm - 0.43f - side * 0.73f) - 0.093f, side - 0.30f);
    const auto crystal = min(min(stem, twig), length(q) - 0.31f);
    const auto resolved = smoothstep(0.48f, 0.84f, grain.z) * (1.0f - smoothstep(0.24f, 0.48f, blur));
    const auto edge = mix(mix(cluster, crystal, resolved), length(d) - 0.71f, softness);
    const auto width = 0.19f + 0.89f * softness - 0.10f * resolved;
    const auto coverage = (1.0f - smoothstep((-width), width, edge));
    const auto glint = smoothstep(0.93f, 1.0f, sin(((phase * 1.73f) + spin)));
    const auto light = (((0.51f + (0.25f * r.z)) + (0.22f * face)) + (0.32f * glint));
    return (coverage * min(light, 1.0f));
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
    const auto t = rune_param(0u, u_rune);
    const auto uv = (((in.uv * u_rune.pixel_size) - u_rune.layer_offset) / max(u_rune.layer_size, float2(1.0f)));
    const auto aspect = (u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0f));
    const auto pa = float2((uv.x * aspect), uv.y);
    const auto far_flakes = (snow_layer(pa, t, 13.7f, 0.051f, 3.1f, 0.041f, 0.53f) * 0.65f);
    const auto back = (snow_layer(pa, t, 10.4f, 0.077f, 7.7f, 0.048f, 0.27f) * 0.85f);
    const auto mid = snow_layer(pa, t, 8.3f, 0.105f, 13.9f, 0.056f, 0.07f);
    const auto front = (snow_layer(pa, t, 5.9f, 0.147f, 23.3f, 0.064f, 0.24f) * 0.96f);
    const auto near_flakes = (snow_layer(pa, t, 3.6f, 0.208f, 41.5f, 0.071f, 0.95f) * 0.48f);
    const auto acc = (1.0f - (((((1.0f - far_flakes) * (1.0f - back)) * (1.0f - mid)) * (1.0f - front)) * (1.0f - near_flakes)));
    const auto sumw = ((((far_flakes + back) + mid) + front) + near_flakes);
    const auto colsum = (((float3(0.84f, 0.91f, 1.0f) * far_flakes) + (float3(0.91f, 0.96f, 1.0f) * (back + near_flakes))) + (float3(0.98f, 0.99f, 1.0f) * (mid + front)));
    const auto fade = (smoothstep(0.0f, 0.9f, t) * (1.0f - smoothstep(5.0f, 6.0f, t)));
    const auto alpha = (clamp(acc, 0.0f, 1.0f) * fade);
    if (((alpha <= 0.0f) || (sumw <= 0.0f))) {
        return rune_from_srgb(float4(0.0f, 0.0f, 0.0f, 0.0f));
    }
    const auto rgb = (colsum / sumw);
    return rune_from_srgb(float4(rgb, alpha));
}

