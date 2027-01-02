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

float fire_hash(float2 p) {
    auto q = fract((p * float2(0.1031f, 0.103f)));
    q = (q + dot(q, (q.yx + float2(33.33f, 33.33f))));
    return fract(((q.x + q.y) * q.x));
}

float fire_noise(float2 p) {
    const auto i = floor(p);
    const auto f = fract(p);
    const auto u = ((f * f) * (3.0f - (2.0f * f)));
    const auto a = fire_hash(i);
    const auto b = fire_hash((i + float2(1.0f, 0.0f)));
    const auto c = fire_hash((i + float2(0.0f, 1.0f)));
    const auto d = fire_hash((i + float2(1.0f, 1.0f)));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float2 fire_octave(float2 p) {
    return (float2(((1.68f * p.x) - (1.21f * p.y)), ((1.21f * p.x) + (1.68f * p.y))) + float2(17.9f, 31.3f));
}

float fire_fbm(float2 p) {
    const auto q = fire_octave(p);
    const auto r = fire_octave(q);
    return ((((0.54f * fire_noise(p)) + (0.27f * fire_noise(q))) + (0.13f * fire_noise(r))) + (0.06f * fire_noise(fire_octave(r))));
}

float fire_embers(float x, float y, float t, float cols, float seed) {
    const auto id = floor((x * cols));
    const auto clock = ((t * (0.45f + (0.4f * fire_hash(float2(id, seed))))) + fire_hash(float2(id, (seed + 8.7f))));
    const auto age = fract(clock);
    const auto key = float2(id, (floor(clock) + seed));
    const auto a = fire_hash(key);
    const auto b = fire_hash((key + float2(11.7f, 26.3f)));
    const auto dy = ((0.035f + (age * (0.2f + (0.29f * a)))) - y);
    if (((dy < (-0.018f)) || (dy > 0.045f))) {
        return 0.0f;
    }
    const auto lag = max(dy, 0.0f);
    const auto drift = (0.18f * sin((((11.0f * age) + (a * 37.0f)) - (lag * 39.0f))));
    const auto dx = ((((fract((x * cols)) - 0.4f) - (b * 0.2f)) - drift) / cols);
    const auto radius = ((0.027f + (0.038f * b)) / cols);
    const auto d = (float2(dx, (dy * 0.72f)) / radius);
    const auto rr = dot(d, d);
    const auto head = (exp((-rr)) + (0.24f * exp(((-rr) * 0.085f))));
    const auto tail = (((0.65f * exp(((((-d.x) * d.x) * 1.6f) - (abs(d.y) * 0.22f)))) * smoothstep(0.0f, radius, dy)) * (1.0f - smoothstep(0.02f, 0.045f, dy)));
    const auto flicker = (0.82f + (0.18f * sin(((17.0f * t) + (b * 53.0f)))));
    return ((((head + tail) * flicker) * smoothstep(0.0f, 0.13f, age)) * (1.0f - smoothstep(0.55f, 1.0f, age)));
}

float4 fire_plume(float x, float y, float t) {
    const auto flow = float2((x * 9.0f), ((y * 11.0f) - (t * 3.6f)));
    const auto roll = (fire_fbm(flow) - 0.5f);
    const auto eddy = (fire_fbm(((flow * 1.71f) + float2(((roll * 2.1f) + 41.7f), ((-t) * 0.9f)))) - 0.5f);
    const auto bend = (((0.042f + (0.105f * smoothstep(0.0f, 0.18f, y))) * roll) + (0.028f * eddy));
    const auto p = float2((x + bend), (y + (eddy * 0.051f)));
    const auto fuel = (fire_noise(float2((p.x * 11.5f), ((t * 0.83f) + 37.1f))) - 0.5f);
    const auto rear = (fire_fbm(((p * float2(21.0f, 7.5f)) - float2(2.7f, (t * 2.3f)))) - 0.5f);
    const auto front = (fire_fbm(float2(((p.x + (eddy * 0.018f)) * 46.0f), ((p.y * 13.0f) - (t * 5.6f)))) - 0.5f);
    const auto plume = ((((0.3f + (0.52f * fuel)) + (1.16f * rear)) + (0.32f * eddy)) - (2.99f * y));
    const auto sheet = ((((0.31f + (0.38f * fuel)) + (1.08f * front)) + (0.48f * rear)) - (3.95f * y));
    const auto fold = (1.0f - smoothstep(0.0f, 0.063f, abs((sheet - 0.035f))));
    const auto filament = (fold * smoothstep((-0.17f), 0.24f, (plume + 0.13f)));
    // Advect fine hot ribbons with the same distortion as the broad flame.
    const auto curl = fire_noise(float2(p.x * 143.0f + 3.1f * front, p.y * 41.0f - t * 13.0f));
    const auto ribbon = (curl - 0.5f) * smoothstep(0.0f, 0.09f, y);
    const auto density = max(plume * 0.78f, sheet) + 0.078f * filament + 0.079f * ribbon;
    const auto heat = clamp(1.43f * density + 0.30f * front + 0.19f * filament + 0.11f + 0.21f * ribbon, 0.0f, 1.0f);
    const auto flame = float3((0.63f + (0.37f * (1.0f - exp(((-8.0f) * heat))))), (0.022f + (heat * (1.36f - (0.39f * heat)))), (0.012f + ((heat * heat) * (0.16f + ((0.68f * heat) * heat)))));
    const auto edge = (1.0f - smoothstep(0.19f, 0.285f, y));
    const auto body = (smoothstep((-0.094f), 0.18f, density) * edge);
    const auto glow = ((0.36f * smoothstep((-0.38f), 0.22f, (plume + (0.28f * roll)))) * edge);
    const auto smoke = (((0.13f * smoothstep(0.0f, 0.31f, (rear + (roll * 0.6f)))) * smoothstep(0.08f, 0.19f, y)) * (1.0f - smoothstep(0.2f, 0.34f, y)));
    const auto haze = (((float3(0.36f, 0.29f, 0.27f) * smoke) * (1.0f - glow)) + (float3(1.0f, 0.23f, 0.026f) * glow));
    const auto alpha = (body + ((glow + (smoke * (1.0f - glow))) * (1.0f - body)));
    return float4(((flame * body) + (haze * (1.0f - body))), alpha);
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
    const auto t = clamp(rune_param(0u, u_rune), 0.0f, 8.0f);
    const auto uv = (((in.uv * u_rune.pixel_size) - u_rune.layer_offset) / u_rune.layer_size);
    const auto aspect = (u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0f));
    const auto sx = (uv.x * aspect);
    const auto hgt = (1.0f - uv.y);
    const auto grow = smoothstep(0.0f, 0.5f, t);
    const auto fade = (1.0f - smoothstep(6.8f, 7.9f, t));
    const auto env_alpha = (grow * fade);
    const auto top_scale = (mix(0.3f, 1.0f, grow) * mix(0.4f, 1.0f, fade));
    if (((hgt > 0.55f) || (env_alpha <= 0.0f))) {
        return float4(0.0f);
    }
    const auto y = (hgt / top_scale);
    auto fire = float4(0.0f);
    if ((y < 0.34f)) {
        fire = fire_plume(sx, y, t);
    }
    const auto embers = min(1.0f, (fire_embers(sx, hgt, t, 27.0f, 3.7f) + fire_embers(sx, hgt, t, 47.0f, 19.3f)));
    const auto spark = mix(float3(1.0f, 0.22f, 0.015f), float3(1.0f, 0.89f, 0.47f), embers);
    const auto premult = ((fire.rgb * (1.0f - embers)) + (spark * embers));
    const auto alpha = ((fire.a * (1.0f - embers)) + embers);
    const auto out_col = (premult / max(alpha, 0.0001f));
    return rune_from_srgb(float4(out_col, clamp((alpha * env_alpha), 0.0f, 1.0f)));
}

