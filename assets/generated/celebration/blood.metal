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

float blood_hash(float2 p) {
    auto q = fract((p * float2(0.1031f, 0.103f)));
    q = (q + dot(q, (q.yx + float2(33.33f, 33.33f))));
    return fract(((q.x + q.y) * q.x));
}

float blood_noise(float2 p) {
    const auto i = floor(p);
    const auto f = fract(p);
    const auto u = ((f * f) * (3.0f - (2.0f * f)));
    const auto a = blood_hash(i);
    const auto b = blood_hash((i + float2(1.0f, 0.0f)));
    const auto c = blood_hash((i + float2(0.0f, 1.0f)));
    const auto d = blood_hash((i + float2(1.0f, 1.0f)));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float4 blood_flow(float col, float seed, float cols, float t, float speed, float density) {
    const auto h1 = blood_hash(float2(col, seed));
    const auto h2 = blood_hash(float2(((col * 1.37f) + 3.1f), (seed * 1.71f)));
    const auto h3 = blood_hash(float2(((col * 2.53f) + 7.7f), (seed + 5.3f)));
    const auto h5 = blood_hash(float2(((col * 6.71f) + 17.3f), (seed + 9.1f)));
    const auto h6 = blood_hash(float2(((col * 8.17f) + 23.7f), (seed * 3.19f)));
    const auto h7 = blood_hash(float2(((col * 9.43f) + 29.3f), (seed + 13.7f)));
    const auto dur = (mix(3.4f, 5.8f, h1) * speed);
    const auto raw = ((t + (h2 * dur)) / dur);
    const auto cyc = floor(raw);
    const auto u = fract(raw);
    const auto gate = blood_hash(float2(((col * 3.17f) + (seed * 7.1f)), ((cyc * 19.73f) + seed)));
    if ((gate > clamp((density + (0.22f * sin((((cyc * 1.93f) + (seed * 1.7f)) + (h1 * 1.5f))))), 0.55f, 0.99f))) {
        return float4((-1.0f), 0.0f, 0.0f, 0.0f);
    }
    const auto swell = mix(0.26f, 0.42f, h3);
    const auto merge_at = (swell + ((1.0f - swell) * mix(0.42f, 0.62f, h5)));
    const auto surge = smoothstep((merge_at - 0.015f), (merge_at + 0.05f), u);
    const auto slide = max(0.0f, ((u - swell) / (1.0f - swell)));
    const auto travel = (pow(slide, mix(1.35f, 2.1f, h6)) + (((0.022f * sin(((slide * 12.0f) + (h1 * 43.0f)))) * slide) * (1.0f - slide)));
    const auto growth = smoothstep(0.0f, swell, u);
    const auto radius = ((((mix(0.23f, 0.406f, h7) * mix(0.35f, 1.0f, growth)) * (1.0f - (0.14f * slide))) * (1.0f + (0.2f * surge))) / cols);
    const auto y = ((mix((-radius), (radius * (0.1f + h2)), growth) + (1.18f * travel)) + (0.055f * surge));
    return float4(y, radius, slide, u);
}

float blood_path(float y, float col, float cols, float phase, float radius) {
    const auto bend = ((((0.54f * sin(((y * 9.3f) + phase))) + (0.29f * sin(((y * 23.8f) + (phase * 1.73f))))) + (0.12f * sin(((y * 57.2f) - phase)))) + (0.05f * sin(((y * 113.0f) + phase))));
    return (((col + 0.5f) / cols) + (((0.48f / cols) - radius) * bend));
}

float4 blood_film(float2 pa, float t, float cols, float seed, float speed, float density) {
    const auto col = floor((pa.x * cols));
    const auto flow = blood_flow(col, seed, cols, t, speed, density);
    const auto rx = flow.y;
    const auto behind = (flow.x - pa.y);
    if (((rx <= 0.0f) || (behind < ((-1.6f) * rx)))) {
        return float4(0.0f);
    }
    const auto phase = (blood_hash(float2(col, (seed + 13.7f))) * 39.0f);
    const auto variation = blood_hash(float2((col + 2.1f), (seed + 4.7f)));
    const auto z = (behind / rx);
    const auto nose = (max((-z), 0.0f) / (1.06f + (0.42f * flow.z)));
    const auto shoulder = (1.0f - smoothstep(0.0f, (2.0f + (2.8f * variation)), z));
    const auto age = smoothstep(0.04f, 0.45f, behind);
    const auto grain = blood_noise(float2((col + seed), (((pa.y * 22.0f) + phase) - (t * 0.16f))));
    const auto pinch = blood_noise(float2((col * 3.7f), ((pa.y * 8.5f) + phase)));
    const auto film = (((0.43f + (0.31f * variation)) + (0.32f * (grain - 0.5f))) - (age * (0.21f + (0.56f * smoothstep(0.62f, 0.97f, pinch)))));
    const auto merger = mix(0.42f, 0.62f, blood_hash(float2(((col * 6.71f) + 17.3f), (seed + 9.1f))));
    const auto gap = ((max((merger - flow.z), 0.0f) * flow.x) * 2.8f);
    const auto pulse = ((1.0f - smoothstep(0.0f, 2.3f, abs((z - (gap / rx))))) * smoothstep(0.08f, 0.24f, flow.z));
    const auto width = (rx * mix(clamp((film + (0.27f * pulse)), 0.0f, 0.94f), 1.0f, shoulder));
    if ((width < 0.00018f)) {
        return float4(0.0f);
    }
    const auto cx = blood_path(pa.y, col, cols, phase, width);
    const auto nx = ((pa.x - cx) / width);
    const auto section = ((1.0f - (nx * nx)) - (nose * nose));
    if ((section <= 0.0f)) {
        return float4(0.0f);
    }
    const auto fade = (smoothstep(0.0f, 0.025f, flow.w) * (1.0f - smoothstep(0.95f, 1.0f, flow.w)));
    const auto depth = (((sqrt(section) * (0.57f + (40.0f * width))) * mix((0.64f + (0.27f * grain)), 1.16f, shoulder)) * fade);
    const auto ny = ((nose - ((1.45f * shoulder) * (1.0f - shoulder))) + ((grain - 0.5f) * 0.34f));
    return float4(depth, nx, ny, ((0.16f + (0.84f * grain)) * (0.36f + (0.64f * shoulder))));
}

float4 blood_join(float4 a, float4 b) {
    if ((a.x <= 0.0f)) {
        return b;
    }
    if ((b.x <= 0.0f)) {
        return a;
    }
    const auto weight = smoothstep((-0.16f), 0.16f, (b.x - a.x));
    return float4((a.x + b.x), mix(a.yzw, b.yzw, weight));
}

float4 blood_light(float4 film) {
    const auto depth = film.x;
    const auto transmission = exp(((-1.43f) * depth));
    const auto alpha = (1.0f - exp(((-3.8f) * depth)));
    const auto nx = film.y;
    const auto ny = film.z;
    const auto red = (float3(0.22f, 0.004f, 0.026f) + (float3(0.65f, 0.034f, 0.056f) * transmission));
    const auto bounce = smoothstep(0.45f, 0.96f, ((nx * 0.74f) + (ny * 0.66f)));
    const auto strip = (((nx + 0.64f) - (ny * 0.27f)) + ((ny * ny) * 0.46f));
    const auto key = (exp((((-strip) * strip) * 103.0f)) * (1.0f - smoothstep(0.1f, 0.66f, ny)));
    const auto soft = exp((((-strip) * strip) * 12.0f));
    const auto lip = exp(((-abs(((ny - 0.79f) + ((nx * nx) * 0.55f)))) * 22.0f));
    // A narrow cool reflection on the opposite wall follows the liquid normal.
    const auto rim_axis = nx - 0.79f + 0.24f * ny;
    const auto rim_light = exp(-rim_axis * rim_axis * 185.0f) * smoothstep(0.18f, 0.83f, depth);
    const auto spec = min(1.0f, (key * 0.83f + soft * 0.18f + lip * 0.28f + rim_light * 0.43f) * film.w);
    const auto col = mix((red + (float3(0.3f, 0.019f, 0.016f) * bounce)), float3(1.0f, 0.89f, 0.84f), spec);
    return float4((col * alpha), alpha);
}

float3 pool_ripples(float2 pa, float t, float surface) {
    auto ripple = float3(0.0f);
    for (auto i = (-1); (i <= 1); i = (i + 1)) {
        const auto col = (floor((pa.x * 21.0f)) + float(i));
        const auto flow = blood_flow(col, 9.3f, 21.0f, t, 1.45f, 0.94f);
        const auto age = ((flow.x + (flow.y * 1.42f)) - surface);
        if ((age > 0.0f)) {
            const auto phase = (blood_hash(float2(col, (9.3f + 13.7f))) * 39.0f);
            const auto cx = blood_path(surface, col, 21.0f, phase, (flow.y * 0.76f));
            const auto dx = abs((pa.x - cx));
            const auto strength = (((smoothstep(0.0f, 0.034f, age) * (1.0f - smoothstep(0.12f, 0.46f, age))) * (1.0f - smoothstep(0.032f, 0.047f, dx))) * (1.0f - smoothstep(0.95f, 1.0f, flow.w)));
            const auto contact = (exp((((-dx) * dx) * 4500.0f)) * strength);
            const auto front = (length(float2(dx, (((pa.y - surface) - 0.008f) * 3.5f))) - (age * 0.16f));
            const auto wave = ((sin((front * 345.0f)) * exp(((-abs(front)) * 60.0f))) * strength);
            ripple += float3(((contact * 0.009f) + ((sin(((dx * 240.0f) - (age * 35.0f))) * strength) * 0.003f)), wave, contact);
        }
    }
    return ripple;
}

float pool_depth_at(float2 pa, float t) {
    const auto rise = smoothstep(1.2f, 10.0f, t);
    const auto _r_level = (0.25f * pow(rise, 1.5f));
    const auto cells_per_unit = 4.0f;
    const auto cell = floor((pa.x * cells_per_unit));
    const auto cw = (1.0f / cells_per_unit);
    const auto h1 = blood_hash(float2(cell, 71.3f));
    const auto h2 = blood_hash(float2(((cell * 1.73f) + 2.9f), 19.7f));
    const auto h3 = blood_hash(float2(((cell * 2.39f) + 6.1f), 43.1f));
    const auto h4 = blood_hash(float2(((cell * 3.71f) + 9.4f), 7.9f));
    const auto cx = (((cell + 0.5f) + ((h1 - 0.5f) * 0.45f)) * cw);
    const auto rad = (cw * mix(0.29f, (0.49f - (abs((h1 - 0.5f)) * 0.45f)), h2));
    const auto q = clamp((1.0f - pow((abs((pa.x - cx)) / max(rad, 0.001f)), 2.0f)), 0.0f, 1.0f);
    const auto appear = mix(0.5f, 3.4f, h3);
    const auto pgrow = smoothstep(appear, (appear + 2.4f), t);
    const auto rim_noise = (0.82f + (0.36f * blood_noise(float2((pa.x * 26.0f), ((cell * 3.7f) + 11.0f)))));
    const auto puddle = (((mix(0.02f, 0.055f, h4) * pgrow) * pow(q, 1.35f)) * rim_noise);
    const auto und_amp = (0.011f * smoothstep(0.003f, 0.05f, _r_level));
    const auto und = ((((sin(((pa.x * 11.0f) + (t * 1.05f))) * 0.55f) + (sin((((pa.x * 27.0f) - (t * 1.65f)) + 1.7f)) * 0.3f)) + (sin(((pa.x * 53.0f) + (t * 2.2f))) * 0.15f)) * und_amp);
    const auto edge = (((blood_noise(float2((pa.x * 9.0f), (t * 0.08f))) - 0.5f) * 0.01f) * smoothstep(0.01f, 0.12f, _r_level));
    const auto fine = (((blood_noise(float2((pa.x * 68.0f), (t * 0.32f))) - 0.5f) * und_amp) * 0.37f);
    return max((((_r_level + und) + edge) + fine), puddle);
}

float4 pool_layer(float2 pa, float t) {
    if ((pa.y < 0.7f)) {
        return float4(0.0f);
    }
    const auto total = pool_depth_at(pa, t);
    const auto surface = (1.0f - total);
    const auto depth = (pa.y - surface);
    if (((total <= 0.0001f) || (depth < (-0.026f)))) {
        return float4(0.0f);
    }
    auto rip = float3(0.0f);
    if ((depth < 0.065f)) {
        rip = ((pool_ripples(pa, t, surface) * smoothstep(0.0f, 0.018f, total)) * (1.0f - smoothstep(0.034f, 0.065f, depth)));
    }
    const auto below = (depth + rip.x);
    const auto mask = (smoothstep((-0.0008f), 0.0008f, below) * smoothstep(0.0001f, 0.001f, total));
    if ((mask <= 0.0f)) {
        return float4(0.0f);
    }
    const auto cloud = blood_noise(float2((pa.x * 8.0f), ((pa.y * 19.0f) - (t * 0.09f))));
    const auto wine = (float3(0.105f, 0.002f, 0.018f) + ((float3(0.3f, 0.011f, 0.027f) * exp(((-max(depth, 0.0f)) * 10.0f))) * (0.72f + (cloud * 0.47f))));
    auto col = wine;
    if ((below < 0.045f)) {
        const auto patchiness = blood_noise(float2(((pa.x * 39.0f) + (t * 0.38f)), (3.1f + (t * 0.24f))));
        const auto grain = blood_noise(float2((pa.x * 143.0f), (t * 0.65f)));
        const auto light = smoothstep(0.31f, 0.87f, ((patchiness * 0.71f) + (grain * 0.29f)));
        const auto crest = ((below - 0.0013f) - (0.0028f * patchiness));
        const auto glint = (exp(((-abs(crest)) * 740.0f)) * (0.1f + (0.8f * light)));
        const auto rim = exp(((-abs(below)) * 190.0f));
        const auto trough = exp(((-abs((below - 0.009f))) * 215.0f));
        col *= ((1.0f - (0.47f * trough)) - (0.29f * rip.z));
        col += (float3(0.39f, 0.031f, 0.023f) * (rim + (0.36f * rip.y)));
        const auto reflection = (glint + (max(0.0f, rip.y) * (0.27f + (0.4f * light))));
        col = mix(col, float3(1.0f, 0.86f, 0.79f), clamp(reflection, 0.0f, 1.0f));
    }
    return float4((col * mask), mask);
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
    const auto t = clamp(rune_param(0u, u_rune), 0.0f, 12.0f);
    const auto uv = (((in.uv * u_rune.pixel_size) - u_rune.layer_offset) / max(u_rune.layer_size, float2(1.0f)));
    const auto aspect = (u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0f));
    const auto pa = float2((uv.x * aspect), uv.y);
    const auto grow = smoothstep(0.0f, 0.8f, t);
    const auto fade_out = (1.0f - smoothstep(10.1f, 12.0f, t));
    const auto env = (grow * fade_out);
    const auto pool = pool_layer(pa, t);
    auto premult = pool.rgb;
    auto alpha = pool.a;
    if ((alpha < 1.0f)) {
        const auto sec = blood_film(pa, t, 42.0f, 41.7f, 1.9f, 0.95f);
        const auto mid = blood_film(pa, t, 28.0f, 23.9f, 1.55f, 0.92f);
        const auto prim = blood_film(pa, t, 21.0f, 9.3f, 1.45f, 0.94f);
        const auto drops = blood_light(blood_join(blood_join(sec, mid), prim));
        premult += (drops.rgb * (1.0f - alpha));
        alpha += (drops.a * (1.0f - alpha));
        if ((pa.y < 0.09f)) {
            const auto stain = blood_noise(float2((pa.x * 16.0f), 7.31f));
            const auto top_a = (((1.0f - smoothstep(0.0f, 0.09f, pa.y)) * smoothstep(0.35f, 0.72f, stain)) * 0.48f);
            premult += ((float3(0.32f, 0.01f, 0.04f) * top_a) * (1.0f - alpha));
            alpha += (top_a * (1.0f - alpha));
        }
    }
    const auto out_alpha = clamp((alpha * env), 0.0f, 1.0f);
    if ((out_alpha <= 0.001f)) {
        return rune_from_srgb(float4(0.0f, 0.0f, 0.0f, 0.0f));
    }
    const auto rgb = (premult / max(alpha, 0.0001f));
    return rune_from_srgb(float4(clamp(rgb, float3(0.0f), float3(1.0f)), out_alpha));
}

