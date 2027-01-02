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
    const auto x = fract((n * 0.1031f));
    const auto y = (x * (x + 33.33f));
    return fract((y * (y + y)));
}

float3 shell(float r, float angle, float tau, float reach, float count, float seed, float3 tint) {
    if ((r > ((reach * 1.16f) + 0.028f))) {
        return float3(0.0f);
    }
    const auto sector = (fract((angle + (seed * 0.217f))) * count);
    const auto id = (floor(sector) + (seed * 71.3f));
    const auto speed = hash1(id);
    const auto heat = hash1((id * 2.13f));
    const auto jitter = hash1((id * 4.71f));
    const auto behind = ((reach * (0.61f + (0.55f * speed))) - r);
    const auto tail = (reach * (0.26f + (0.55f * hash1((id * 7.91f)))));
    if (((behind < (-0.028f)) || (behind > (tail + 0.018f)))) {
        return float3(0.0f);
    }
    const auto local = (fract(sector) - 0.5f);
    const auto lateral = ((((local + (0.73f * (jitter - 0.5f))) * 6.2831853f) * r) / count);
    const auto edge = 1.0f - smoothstep(0.30f, 0.50f, abs(local));
    const auto age = (max(behind, 0.0f) / max(tail, 0.001f));
    const auto burn = (1.0f - smoothstep((0.53f + (heat * 0.74f)), 1.56f, tau));
    const auto light = (((edge * burn) * (0.55f + (heat * 0.65f))) * (0.87f + (0.13f * sin(((31.0f * tau) + id)))));
    const auto along = (behind - clamp(behind, 0.0f, (0.008f * exp((-tau)))));
    const auto d2 = ((lateral * lateral) + (along * along));
    const auto core = exp(((-d2) / 0.0000038f));
    const auto halo = ((0.88f * exp(((-d2) / 0.000024f))) + (0.23f * exp(((-d2) / 0.00016f))));
    const auto cell = (((r / (0.006f + (jitter * 0.006f))) - (tau * (3.0f + (5.0f * speed)))) + heat);
    // Keep the filament continuous across cinder cells.
    const auto index = floor(cell - 0.5f);
    const auto grain = mix(hash1(index * 3.73f + id), hash1((index + 1.0f) * 3.73f + id),
        smoothstep(0.0f, 1.0f, fract(cell - 0.5f)));
    const auto offset = (lateral + (((grain - 0.5f) * min(age, 1.0f)) * 0.012f));
    const auto gap = (fract(cell) - 0.5f);
    const auto fleck = exp(((((-gap) * gap) * 18.0f) - ((offset * offset) / 0.0000024f)));
    const auto filament = exp((((-lateral) * lateral) / 0.0000016f));
    const auto haze = exp((((-lateral) * lateral) / 0.00003f));
    const auto cooling = (smoothstep(0.0f, 0.004f, behind) * (1.0f - smoothstep(0.0f, 1.0f, age)));
    const auto ember = mix(tint, float3(1.0f, 0.43f, 0.09f), min((age * 1.25f), 1.0f));
    const auto trail = (((ember * ((filament * 0.63f) + (haze * 0.25f))) * (0.25f + grain)) + ((((float3(1.0f, 0.83f, 0.54f) * fleck) * grain) * grain) * 2.9f));
    return (light * ((((float3(1.0f, 0.97f, 0.88f) * core) * 1.95f) + (tint * halo)) + (cooling * trail)));
}

float3 burst(float2 p, float t, float burst_t, float2 ctr, float3 tint, float3 inner_tint, float seed, float scale) {
    const float tau = (t - burst_t);
    const float life = 1.7f;
    if (((tau < 0.0f) || (tau > life))) {
        return float3(0.0f);
    }
    const auto reach = ((scale * 0.71f) * (1.0f - exp(((-0.94f) * tau))));
    const auto fall = ((0.09f * tau) * tau);
    const auto pos = (p - ctr);
    const auto bounds = ((reach * 1.16f) + 0.03f);
    const auto nearest = (pos - float2(0.0f, clamp(pos.y, 0.0f, (fall * 1.35f))));
    if ((dot(nearest, nearest) > (bounds * bounds))) {
        return float3(0.0f);
    }
    const auto inv = (1.0f / max(reach, 0.001f));
    const auto u = min((length((pos - float2(0.0f, fall))) * inv), 1.16f);
    const auto v = min((length((pos - float2(0.0f, ((fall * u) * u)))) * inv), 1.16f);
    const auto d = (pos - float2(0.0f, ((fall * v) * v)));
    const auto r = length(d);
    const auto angle = (atan2(d.y, (d.x + 0.000001f)) * 0.15915494f);
    const auto outer = shell(r, angle, tau, reach, 49.0f, seed, tint);
    const auto middle = shell(r, angle, tau, (reach * 0.84f), 37.0f, (seed + 21.0f), tint);
    const auto inner = shell(r, angle, tau, (reach * 0.54f), 41.0f, (seed + 40.0f), inner_tint);
    const auto ignition = exp(((-tau) * 8.0f));
    const auto flash = (((float3(1.0f, 0.93f, 0.76f) * 2.6f) * exp(((-r) / 0.013f))) + ((inner_tint * 0.86f) * exp(((-r) / (0.029f + (0.13f * tau))))));
    const auto life_fade = (1.0f - smoothstep(0.95f, life, tau));
    // Residual smoke catches the burst, drifting upward as the sparks fall.
    const auto cloud = pos + float2(0.026f, 0.058f) * tau;
    const auto swirl = sin(53.0f * cloud.y + seed + 2.3f * sin(32.0f * cloud.x + tau));
    const auto billow = 0.66f + 0.19f * swirl + 0.15f * sin(67.0f * cloud.x + 2.6f * swirl);
    const auto span = 0.025f + 0.29f * reach;
    const auto scatter = exp(-dot(cloud, cloud) / (span * span)) * billow * smoothstep(0.0f, 0.16f, tau);
    const auto smoke = mix(tint, inner_tint, 0.35f) * scatter * 0.24f * exp(-1.26f * tau);
    return (outer + middle * 0.83f + inner + flash * ignition + smoke) * life_fade;
}

float3 rocket(float2 p, float t, float launch_t, float burst_t, float from_x, float2 ctr, float seed) {
    const float tau = (t - launch_t);
    const float fly = (burst_t - launch_t);
    if (((tau < 0.0f) || (tau > fly))) {
        return float3(0.0f);
    }
    const float s = (tau / fly);
    const float ease = (1.0f - ((1.0f - s) * (1.0f - s)));
    const auto behind = (p.y - mix(1.04f, ctr.y, ease));
    const auto u = clamp(((1.04f - p.y) / (1.04f - ctr.y)), 0.0f, ease);
    const auto x = (mix(from_x, ctr.x, u) + ((sin(((u * 7.0f) + seed)) * 0.008f) * (1.0f - u)));
    const auto dx = (p.x - x);
    if ((((abs(dx) > 0.06f) || (behind < (-0.06f))) || (behind > 0.56f))) {
        return float3(0.0f);
    }
    const auto d2 = ((dx * dx) + (behind * behind));
    const auto hot = float3(1.0f, 0.95f, 0.78f);
    const auto amber = float3(1.0f, 0.49f, 0.08f);
    const auto head = (((hot * 2.2f) * exp(((-d2) / 0.000011f))) + (amber * ((0.95f * exp(((-d2) / 0.000065f))) + (0.32f * exp(((-d2) / 0.00047f))))));
    const auto cell = (((p.y * 115.0f) - (tau * 5.0f)) + seed);
    const auto grain = hash1((floor(cell) + (seed * 67.1f)));
    const auto offset = (dx + (((grain - 0.5f) * behind) * 0.16f));
    const auto gap = (fract(cell) - 0.5f);
    const auto sparks = exp(((((-offset) * offset) / 0.000003f) - ((gap * gap) * 14.0f)));
    const auto trail = ((((hot * sparks) * grain) * 2.1f) + (amber * ((0.85f * exp((((-dx) * dx) / 0.000004f))) + (0.29f * exp((((-dx) * dx) / 0.000052f))))));
    return (head + ((trail * smoothstep(0.0f, 0.004f, behind)) * exp(((-behind) * 8.5f))));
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
    const float t = rune_param(0u, u_rune);
    const float2 local_px = ((in.uv * u_rune.pixel_size) - u_rune.layer_offset);
    const float2 uv = (local_px / max(u_rune.layer_size, float2(1.0f)));
    const float aspect = (u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0f));
    const float2 p = float2((uv.x * aspect), uv.y);
    const float3 pink = float3(1.0f, 0.26f, 0.58f);
    const float3 pink_in = float3(1.0f, 0.62f, 0.78f);
    const float3 gold = float3(1.0f, 0.7f, 0.16f);
    const float3 gold_in = float3(1.0f, 0.88f, 0.45f);
    const float3 cyan = float3(0.22f, 0.88f, 1.0f);
    const float3 cyan_in = float3(0.62f, 0.97f, 1.0f);
    float3 acc = float3(0.0f);
    acc += rocket(p, t, 0.05f, 0.7f, (0.22f * aspect), float2((0.27f * aspect), 0.3f), 1.0f);
    acc += burst(p, t, 0.7f, float2((0.27f * aspect), 0.3f), pink, pink_in, 1.0f, 1.05f);
    acc += rocket(p, t, 0.3f, 0.95f, (0.69f * aspect), float2((0.74f * aspect), 0.22f), 2.0f);
    acc += burst(p, t, 0.95f, float2((0.74f * aspect), 0.22f), gold, gold_in, 2.0f, 1.0f);
    acc += rocket(p, t, 0.6f, 1.25f, (0.48f * aspect), float2((0.52f * aspect), 0.42f), 3.0f);
    acc += burst(p, t, 1.25f, float2((0.52f * aspect), 0.42f), cyan, cyan_in, 3.0f, 0.95f);
    acc += rocket(p, t, 1.05f, 1.65f, (0.13f * aspect), float2((0.16f * aspect), 0.48f), 4.0f);
    acc += burst(p, t, 1.65f, float2((0.16f * aspect), 0.48f), gold, gold_in, 4.0f, 0.85f);
    acc += rocket(p, t, 1.45f, 2.1f, (0.82f * aspect), float2((0.86f * aspect), 0.4f), 5.0f);
    acc += burst(p, t, 2.1f, float2((0.86f * aspect), 0.4f), pink, pink_in, 5.0f, 1.0f);
    acc += rocket(p, t, 1.85f, 2.5f, (0.34f * aspect), float2((0.38f * aspect), 0.18f), 6.0f);
    acc += burst(p, t, 2.5f, float2((0.38f * aspect), 0.18f), cyan, cyan_in, 6.0f, 1.15f);
    acc += rocket(p, t, 2.25f, 2.85f, (0.6f * aspect), float2((0.64f * aspect), 0.52f), 7.0f);
    acc += burst(p, t, 2.85f, float2((0.64f * aspect), 0.52f), gold, gold_in, 7.0f, 0.9f);
    acc += rocket(p, t, 2.65f, 3.2f, (0.19f * aspect), float2((0.22f * aspect), 0.26f), 8.0f);
    acc += burst(p, t, 3.2f, float2((0.22f * aspect), 0.26f), pink, pink_in, 8.0f, 1.1f);
    acc += rocket(p, t, 3.05f, 3.55f, (0.75f * aspect), float2((0.78f * aspect), 0.3f), 9.0f);
    acc += burst(p, t, 3.55f, float2((0.78f * aspect), 0.3f), cyan, cyan_in, 9.0f, 1.0f);
    acc += rocket(p, t, 3.35f, 3.85f, (0.47f * aspect), float2((0.5f * aspect), 0.24f), 10.0f);
    acc += burst(p, t, 3.85f, float2((0.5f * aspect), 0.24f), gold, gold_in, 10.0f, 1.25f);
    const float global_fade = (1.0f - smoothstep(4.25f, 4.92f, t));
    acc *= global_fade;
    const float peak = max(acc.r, max(acc.g, acc.b));
    const float alpha = clamp(peak, 0.0f, 1.0f);
    if ((alpha <= 0.001f)) {
        return float4(0.0f, 0.0f, 0.0f, 0.0f);
    }
    const float3 straight = clamp((acc / alpha), float3(0.0f), float3(1.0f));
    return rune_from_srgb(float4(straight, alpha));
}

