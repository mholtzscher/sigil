#include <metal_stdlib>
using namespace metal;

inline float _rune_sign(float x) { return metal::sign(x); }
inline float2 _rune_sign(float2 x) { return metal::sign(x); }
inline float3 _rune_sign(float3 x) { return metal::sign(x); }
inline float4 _rune_sign(float4 x) { return metal::sign(x); }
inline half _rune_sign(half x) { return metal::sign(x); }
inline half2 _rune_sign(half2 x) { return metal::sign(x); }
inline half3 _rune_sign(half3 x) { return metal::sign(x); }
inline half4 _rune_sign(half4 x) { return metal::sign(x); }
inline int _rune_sign(int x) { return metal::select(metal::select(-1, 1, x > 0), 0, x == 0); }
inline int2 _rune_sign(int2 x) { return metal::select(metal::select(int2(-1), int2(1), x > int2(0)), int2(0), x == int2(0)); }
inline int3 _rune_sign(int3 x) { return metal::select(metal::select(int3(-1), int3(1), x > int3(0)), int3(0), x == int3(0)); }
inline int4 _rune_sign(int4 x) { return metal::select(metal::select(int4(-1), int4(1), x > int4(0)), int4(0), x == int4(0)); }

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

float printer_box(float2 p, float w, float h, float r) {
    const auto d = (abs(p) - float2((w - r), (h - r)));
    return ((length(max(d, float2(0.0f))) + min(max(d.x, d.y), 0.0f)) - r);
}

float rg_aa(constant RuneShaderUniforms& u_rune) {
    return (1.0f / max(u_rune.layer_size.y, 1.0f));
}

float printer_fill(float d, constant RuneShaderUniforms& u_rune) {
    const auto aa = (0.75f * rg_aa(u_rune));
    return (1.0f - smoothstep((-aa), aa, d));
}

float3 printer_lcd(float2 p, float t, float3 lamp) {
    const auto grid = ((p / 0.007f) + float2(8.5f, 2.5f));
    const auto x = floor(grid.x);
    const auto y = floor(grid.y);
    auto mark = 0.0f;
    if (((((x >= 0.0f) && (x < 17.0f)) && (y >= 0.0f)) && (y < 5.0f))) {
        if ((t < 6.0f)) {
            if ((((y >= 1.0f) && (y <= 3.0f)) && (x < (17.0f * fract((t * 0.85f)))))) {
                mark = 1.0f;
            }
        } else {
            if ((x < 5.0f)) {
                if (((((y == 0.0f) || ((x == 3.0f) && (y < 4.0f))) || (((y == 4.0f) && (x >= 1.0f)) && (x <= 2.0f))) || ((x == 0.0f) && (y == 3.0f)))) {
                    mark = 1.0f;
                }
            } else {
                if (((x >= 6.0f) && (x <= 10.0f))) {
                    if (((((y == 0.0f) && (abs((x - 8.0f)) < 2.0f)) || ((y > 0.0f) && (abs((x - 8.0f)) == 2.0f))) || (y == 2.0f))) {
                        mark = 1.0f;
                    }
                } else {
                    if (((x >= 12.0f) && ((abs((x - 14.0f)) == 2.0f) || ((y + abs((x - 14.0f))) == 2.0f)))) {
                        mark = 1.0f;
                    }
                }
            }
        }
    }
    const auto cell = abs((fract(grid) - float2(0.5f)));
    const auto dots = (1.0f - smoothstep(0.32f, 0.54f, max(cell.x, cell.y)));
    const auto glass = (lamp * ((0.87f + (p.y * 5.0f)) - (dots * 0.05f)));
    const auto glare = (1.0f - smoothstep((-0.004f), 0.001f, (p.y + (p.x * 0.25f))));
    return (mix(glass, float3(0.075f, 0.042f, 0.038f), (mark * (0.53f + (0.47f * dots)))) + float3((0.09f * glare)));
}

float3 printer_controls(float2 p, float t, float3 base, constant RuneShaderUniforms& u_rune) {
    const auto blink = smoothstep((-0.35f), 0.15f, sin((((t - 6.0f) * 15.0f) + 1.5f)));
    const auto jam = smoothstep(5.94f, 6.0f, t);
    const auto power = ((1.0f - smoothstep(10.0f, 10.16f, t)) * (1.0f - ((jam * 0.59f) * (1.0f - blink))));
    const auto ready = mix(float3(0.55f, 1.0f, 0.58f), float3(1.0f, 0.73f, 0.16f), smoothstep(4.1f, 5.7f, t));
    const auto lamp = ((mix(ready, float3(1.18f, 0.22f, 0.09f), jam) * power) + float3(0.075f));
    const auto bezel = printer_box(p, 0.116f, 0.046f, 0.012f);
    auto c = mix(base, (base * 1.3f), printer_fill((bezel - 0.002f), u_rune));
    c = mix(c, (base * 0.23f), printer_fill(bezel, u_rune));
    c = mix(c, (float3(0.26f, 0.27f, 0.27f) - float3((p.y * 2.0f))), printer_fill((bezel + 0.005f), u_rune));
    const auto lcd = (p + float2(0.029f, 0.0f));
    const auto window_d = printer_box(lcd, 0.068f, 0.024f, 0.004f);
    c = mix(c, float3(0.074f, 0.068f, 0.066f), printer_fill((window_d - 0.005f), u_rune));
    if ((window_d < 0.004f)) {
        c = mix(c, printer_lcd(lcd, t, lamp), printer_fill(window_d, u_rune));
    }
    const auto led = float2((abs((p.x - 0.074f)) - 0.014f), (p.y + 0.019f));
    const auto hot = (lamp * (0.25f + (0.95f * step(0.074f, p.x))));
    const auto d = length(led);
    c = mix(c, float3(0.065f), printer_fill((d - 0.01f), u_rune));
    c = mix(c, (hot * (1.05f - (led.y * 39.0f))), printer_fill((d - 0.007f), u_rune));
    c += (hot * (0.36f / (1.0f + ((5900.0f * d) * d))));
    const auto key_d = printer_box((p - float2(0.074f, 0.012f)), 0.022f, 0.012f, 0.005f);
    c = mix(c, float3(0.085f), printer_fill((key_d - 0.003f), u_rune));
    c = mix(c, (float3(0.61f, 0.63f, 0.58f) - float3(((p.y - 0.012f) * 12.0f))), printer_fill(key_d, u_rune));
    return (c + (lamp * (((0.19f * jam) * power) * (1.0f - smoothstep(0.0f, 0.055f, window_d)))));
}

float3 printer_lid(float2 p, float3 base, constant RuneShaderUniforms& u_rune) {
    const auto q = float2((p.x * (1.0f + ((0.641f - p.y) * 1.55f))), (p.y - 0.605f));
    const auto well = printer_box(q, 0.229f, 0.026f, 0.011f);
    auto c = mix(base, (base * 1.13f), printer_fill((well - 0.002f), u_rune));
    c = mix(c, (base * (0.66f + (q.y * 9.0f))), printer_fill(well, u_rune));
    const auto slot = printer_box(q, 0.216f, 0.015f, 0.006f);
    c = mix(c, (base * 0.31f), printer_fill((slot - 0.003f), u_rune));
    const auto roller = abs((fract(((q.x * 14.0f) + 0.5f)) - 0.5f));
    const auto rubber = (0.12f * (1.0f - smoothstep(0.001f, 0.008f, abs((q.y + 0.006f)))));
    const auto inside = (float3(0.067f, 0.06f, 0.062f) + float3((rubber * step(roller, 0.24f))));
    c = mix(c, inside, printer_fill(slot, u_rune));
    return mix(c, (base * 0.61f), printer_fill((abs((abs(q.x) - 0.247f)) - 0.0013f), u_rune));
}

float3 printer_drawer(float2 p, float3 base, constant RuneShaderUniforms& u_rune) {
    const auto panel = printer_box(p, 0.252f, 0.038f, 0.009f);
    auto c = mix(base, (base * 0.31f), printer_fill((panel - 0.003f), u_rune));
    const auto bevel = (0.13f * smoothstep(0.031f, 0.038f, abs(p.y)));
    c = mix(c, (base * (1.03f - (_rune_sign(p.y) * bevel))), printer_fill(panel, u_rune));
    const auto handle_d = printer_box((p + float2(0.0f, 0.006f)), 0.081f, 0.019f, 0.013f);
    c = mix(c, (base * 1.18f), printer_fill((handle_d - 0.002f), u_rune));
    c = mix(c, (base * (0.18f + (0.65f * smoothstep((-0.009f), 0.014f, p.y)))), printer_fill(handle_d, u_rune));
    const auto lip = printer_box((p + float2(0.0f, 0.021f)), 0.083f, 0.006f, 0.005f);
    c = mix(c, (base * (0.96f - (22.0f * (p.y + 0.021f)))), printer_fill(lip, u_rune));
    const auto gauge = printer_box((p - float2(0.214f, 0.0f)), 0.007f, 0.021f, 0.004f);
    return mix(c, mix(float3(0.18f), float3(0.92f, 0.48f, 0.18f), step(0.008f, p.y)), printer_fill(gauge, u_rune));
}

float2 rg_offset(float t) {
    const auto lift = (0.56f * (1.0f - smoothstep(0.1f, 0.91f, t)));
    const auto settle = (0.014f * (smoothstep(0.91f, 1.1f, t) - smoothstep(0.68f, 0.91f, t)));
    const auto motor = (smoothstep(0.91f, 1.1f, t) * (1.0f - smoothstep(9.8f, 9.96f, t)));
    const auto strength = (0.0007f + (0.012f * smoothstep(6.0f, 9.8f, t)));
    const auto vibration = float2(sin((71.0f * t)), (0.48f * sin((103.0f * t))));
    return (float2(0.0f, (lift + settle)) + ((vibration * motor) * strength));
}

float rg_floor(float t) {
    const auto age = max((t - 10.32f), 0.0f);
    const auto rebound = ((0.008f * exp(((-12.0f) * age))) * sin((34.0f * age)));
    return (mix(0.57f, 0.855f, smoothstep(10.0f, 10.32f, t)) - rebound);
}

float4 rg_ink(float3 rgb, float alpha) {
    const auto a = clamp(alpha, 0.0f, 1.0f);
    return float4((clamp(rgb, float3(0.0f), float3(1.0f)) * a), a);
}

float4 rg_over(float4 back, float4 front) {
    return (front + (back * (1.0f - front.a)));
}

float4 rg_printer(float2 p, float t, constant RuneShaderUniforms& u_rune) {
    if (((p.y < 0.53f) || (abs(p.x) > 0.54f))) {
        return float4(0.0f);
    }
    const auto body_pos = (p - rg_offset(t));
    const auto lid = rg_floor(t);
    const auto crush = ((lid - 0.57f) / 0.285f);
    if (((body_pos.y < ((lid - 0.006f) - (0.064f * crush))) || (body_pos.y > 0.99f))) {
        return float4(0.0f);
    }
    const auto footprint = float2(max(((abs((body_pos.x - 0.035f)) - 0.22f) - (0.05f * crush)), 0.0f), ((body_pos.y - 0.919f) * 4.3f));
    const auto shade = (0.42f * exp(((-69.0f) * dot(footprint, footprint))));
    const auto contact = (0.62f * (1.0f - smoothstep(0.0f, 0.034f, length((footprint * float2(0.4f, 0.48f))))));
    const auto shadow = rg_ink(float3(0.043f, 0.026f, 0.038f), (shade + contact));
    if (((abs(body_pos.x) > (0.31f + (0.12f * crush))) || (body_pos.y > 0.925f))) {
        return shadow;
    }
    const auto x = body_pos.x;
    const auto wing = max((abs(x) - 0.115f), 0.0f);
    const auto fold = (wing * ((0.112f + (0.063f * sin((64.0f * x)))) + (0.041f * sin((103.0f * x)))));
    const auto body_height = ((0.92f - body_pos.y) / ((0.92f - lid) + (crush * fold)));
    const auto bulge = (1.0f + (crush * (0.15f + (0.19f * (1.0f - abs(((2.0f * body_height) - 1.0f)))))));
    const auto y = (0.92f - (0.35f * body_height));
    const auto q = float2(((x / max(1.0f, bulge)) + ((crush * 0.012f) * sin((55.0f * y)))), y);
    const auto ax = abs(q.x);
    const auto taper = ((0.43f * max((0.643f - y), 0.0f)) + (0.011f * smoothstep(0.786f, 0.808f, y)));
    const auto shell_d = printer_box(float2((ax + taper), (y - 0.739f)), 0.305f, 0.169f, 0.019f);
    const auto foot = printer_box(float2((ax - 0.229f), (y - 0.905f)), 0.038f, 0.015f, 0.007f);
    const auto under = rg_over(shadow, rg_ink(float3(0.115f, 0.108f, 0.1f), printer_fill(foot, u_rune)));
    if ((shell_d > 0.005f)) {
        return under;
    }
    const auto roll = smoothstep(0.628f, 0.663f, y);
    const auto side = smoothstep(0.27f, 0.306f, (ax + taper));
    const auto gleam = (1.0f - smoothstep(0.0f, 0.009f, abs((y - 0.636f))));
    const auto light = ((((((1.04f - (0.33f * q.x)) - (0.155f * roll)) - (0.23f * (y - 0.57f))) + (0.14f * gleam)) - (side * (0.135f + (0.125f * _rune_sign(q.x))))) - (0.26f * smoothstep(0.884f, 0.91f, y)));
    auto c = ((float3(0.955f, 0.917f, 0.816f) * light) + (float3(0.0f, 0.005f, 0.052f) * roll));
    if ((y < 0.641f)) {
        c = printer_lid(q, c, u_rune);
    } else {
        if ((y > 0.805f)) {
            c = printer_drawer((q - float2(0.0f, 0.854f)), c, u_rune);
        } else {
            if ((q.x > (-0.006f))) {
                c = printer_controls((q - float2(0.142f, 0.722f)), t, c, u_rune);
            } else {
                if ((((ax > 0.054f) && (ax < 0.266f)) && (abs((y - 0.722f)) < 0.048f))) {
                    const auto ridge = ((fract((((y - 0.722f) / 0.014f) + 0.5f)) - 0.5f) * 0.014f);
                    const auto vent = printer_box(float2((ax - 0.16f), ridge), 0.099f, 0.0036f, 0.003f);
                    c = mix(c, (c * 1.18f), printer_fill((vent - 0.002f), u_rune));
                    c = mix(c, (c * (0.26f + (36.0f * ridge))), printer_fill(vent, u_rune));
                }
            }
        }
    }
    // Contact shade beneath the overhanging lid and a cool edge on the moulding.
    const auto recess = max(y - 0.641f, 0.0f);
    const auto occlusion = smoothstep(0.638f, 0.644f, y) * exp(-recess * 96.0f);
    const auto bevel = exp(-abs(shell_d + 0.003f) * 510.0f) * side;
    c = c * (1.0f - 0.22f * occlusion) + float3(0.12f, 0.15f, 0.19f) * bevel;
    const auto joint = abs(y - 0.797f);
    c *= ((0.98f - (0.5f * printer_fill((joint - 0.002f), u_rune))) - (0.25f * (1.0f - smoothstep(0.0f, 0.017f, joint))));
    if ((crush > 0.0f)) {
        const auto zig = ((abs((fract((13.0f * y)) - 0.5f)) * 0.037f) + (abs((fract((31.0f * y)) - 0.5f)) * 0.015f));
        const auto split_d = abs((((ax - 0.101f) - zig) - ((y - 0.57f) * (0.23f + (0.15f * _rune_sign(q.x))))));
        const auto fissure = min(split_d, abs((((q.x + 0.038f) + zig) + ((y - 0.68f) * 0.26f))));
        const auto gap = (crush * max(0.001f, (0.012f - (0.034f * (y - 0.57f)))));
        c *= (1.0f - (crush * (0.25f + (0.21f * sin(((58.0f * y) + (11.0f * x)))))));
        c = mix(c, float3(0.96f, 0.9f, 0.79f), (crush * printer_fill(((fissure - gap) - 0.003f), u_rune)));
        c = mix(c, float3(0.086f, 0.066f, 0.058f), (crush * printer_fill((fissure - gap), u_rune)));
    }
    const auto grain = fract((52.982f * fract(dot(floor((q * 950.0f)), float2(0.06711f, 0.00584f)))));
    return rg_over(under, rg_ink((c + float3(((grain - 0.5f) * 0.027f))), printer_fill(shell_d, u_rune)));
}

float paper_box(float2 q, float w, float h) {
    return max((abs(q.x) - w), (abs(q.y) - h));
}

float paper_heading(float2 q) {
    const auto a = (q - float2(0.16f, 0.15f));
    const auto b = (q - float2(0.346f, 0.15f));
    const auto c = (q - float2(0.54f, 0.15f));
    const auto tee = min(paper_box(a, 0.023f, 0.077f), paper_box((a + float2(0.0f, 0.061f)), 0.08f, 0.016f));
    const auto stem = paper_box((b + float2(0.056f, 0.0f)), 0.022f, 0.077f);
    const auto bowl = (abs(paper_box((b + float2(0.0f, 0.026f)), 0.056f, 0.034f)) - 0.017f);
    const auto bars = paper_box(float2(c.x, min(abs(c.y), abs((abs(c.y) - 0.061f)))), 0.076f, 0.016f);
    const auto joins = paper_box(float2((c.x - metal::select((-0.055f), 0.055f, (c.y > 0.0f))), (abs(c.y) - 0.03f)), 0.021f, 0.032f);
    return min(tee, min(min(stem, bowl), min(bars, joins)));
}

float3 paper_print(float2 uv, float aa) {
    const auto navy = float3(0.095f, 0.142f, 0.205f);
    auto stock = float3(0.994f, 0.977f, 0.914f);
    if ((uv.y < 0.25f)) {
        const auto id = paper_box((uv - float2(0.81f, 0.19f)), 0.105f, 0.021f);
        const auto glyph = min(paper_heading(uv), id);
        stock = mix(stock, navy, (1.0f - smoothstep((-aa), aa, glyph)));
        const auto wire = abs((length(float2((uv.x - 0.81f), max((uv.y - 0.082f), 0.0f))) - 0.032f));
        stock = mix(stock, float3(0.83f, 0.085f, 0.025f), (1.0f - smoothstep(0.007f, (0.014f + aa), wire)));
    } else {
        if (((abs((uv.x - 0.5f)) < 0.425f) && (uv.y < 0.93f))) {
            const auto row = ((uv.y - 0.28f) * 12.5f);
            const auto rule = abs((fract((row + 0.5f)) - 0.5f));
            const auto column = min(abs((uv.x - 0.224f)), abs((uv.x - 0.733f)));
            const auto lines = min((rule * 0.08f), column);
            auto density = (0.4f * (1.0f - smoothstep(0.002f, (0.005f + aa), lines)));
            const auto word = fract(((uv.x * 8.0f) + (floor(row) * 0.37f)));
            // Filter the print in page coordinates as the folds compress it.
            const auto text_edge = max((abs(word - 0.39f) - 0.39f) / 8.0f, (abs(fract(row) - 0.51f) - 0.095f) * 0.08f);
            const auto strokes = sin(uv.x * 559.2f) * (1.0f - smoothstep(0.002f, 0.006f, aa));
            density = mix(density, 0.46f + 0.15f * strokes, 1.0f - smoothstep(-aa, aa, text_edge));
            if (((abs((uv.y - 0.278f)) < 0.012f) || (uv.y > 0.914f))) {
                density = 0.89f;
            }
            stock = mix(stock, navy, density);
            const auto d = ((uv - float2(0.686f, 0.695f)) * float2(0.74f, 1.0f));
            const auto ring = (abs((length(d) - 0.107f)) - 0.009f);
            const auto crossbar = max((abs((abs((d.x + (0.32f * d.y))) - abs((d.y - (0.32f * d.x))))) - 0.019f), (length(d) - 0.077f));
            stock = mix(stock, float3(0.83f, 0.065f, 0.028f), (0.91f * (1.0f - smoothstep((-aa), aa, min(ring, crossbar)))));
        }
    }
    return stock;
}

float4 paper_sheet(float2 delta, float height, float angle, float phase, float landed, float jam, constant RuneShaderUniforms& u_rune) {
    const auto cs = cos(angle);
    const auto sn = sin(angle);
    const auto v = (delta / float2(height, (height * (1.0f - (0.87f * landed)))));
    const auto q = float2(((v.x * cs) + (v.y * sn)), ((v.y * cs) - (v.x * sn)));
    if (((abs(q.y) > 0.66f) || (abs(q.x) > 0.58f))) {
        return float4(0.0f);
    }
    const auto roll = sin(phase);
    const auto width = (0.74f * (1.0f - ((((((1.0f - jam) * 0.78f) * roll) * roll) * roll) * roll)));
    const auto bend = (phase + (q.y * 5.7f));
    const auto fold = fract((((4.1f * q.y) + (1.2f * abs((q.x + 0.08f)))) + (0.13f * sin(phase))));
    const auto pleat = ((4.0f * abs((fold - 0.5f))) - 1.0f);
    const auto span = (width * ((1.0f + ((0.24f * roll) * q.y)) + (jam * ((0.1f * pleat) - 0.15f))));
    const auto x = (((q.x - (0.042f * sin(bend))) - ((jam * 0.033f) * pleat)) / span);
    const auto y = ((q.y - ((0.068f * roll) * (((4.0f * x) * x) - 0.4f))) - ((jam * 0.045f) * pleat));
    const auto edge = max(((abs(x) - 0.5f) * span), (abs(y) - 0.5f));
    const auto aa = (rg_aa(u_rune) / height);
    if ((edge > (0.055f + aa))) {
        return float4(0.0f);
    }
    const auto shadow = rg_ink(float3(0.07f, 0.055f, 0.045f), ((0.16f + (0.32f * landed)) * (1.0f - smoothstep((-0.01f), 0.054f, edge))));
    if ((edge > aa)) {
        return shadow;
    }
    const auto tint = paper_print(float2(x, y) + float2(0.5f), aa * (1.0f + 0.62f * jam + 2.0f * landed));
    const auto ridge = ((0.16f * cos(bend)) - ((0.17f * x) * roll));
    const auto crease = (jam * (((0.27f * pleat) - (0.28f * smoothstep(0.47f, 0.53f, fold))) - (0.26f * y)));
    const auto light = ((((0.884f - (0.115f * y)) - (0.085f * x)) + ridge) + crease);
    const auto rim = (0.1f * smoothstep((-0.017f), 0.0f, edge));
    const auto rgb = ((tint * (light + rim)) + (float3(0.0f, 0.021f, 0.062f) * (1.0f - light)));
    return rg_over(shadow, rg_ink(rgb, (1.0f - smoothstep((-aa), aa, edge))));
}

float4 rg_paper(float2 p, float t, constant RuneShaderUniforms& u_rune) {
    auto ink = float4(0.0f);
    if ((((t < 3.0f) || (abs(p.x) > 1.16f)) || (p.y > 1.03f))) {
        return ink;
    }
    const auto slot = float2(0.0f, 0.605f);
    const auto count = metal::select(16, 27, (t >= 10.0f));
    for (auto i = 0; (i < count); i += 1) {
        const auto burst = (i >= 16);
        const auto n = float(i);
        const auto feed = (1.0f - (n / 16.0f));
        const auto launch = metal::select(((6.0f - ((2.4f * feed) * feed)) - (0.6f * feed)), (10.0f + ((n - 16.0f) * 0.019f)), burst);
        if ((t < launch)) {
            break;
        }
        const auto a = fract(((n * 0.618034f) + 0.31f));
        const auto b = fract(((n * 0.414214f) + 0.73f));
        const auto side = metal::select((-1.0f), 1.0f, (fract((n * 0.5f)) > 0.0f));
        const auto duration = metal::select((1.64f + b), (2.8f + (1.27f * b)), burst);
        const auto u = min(((t - launch) / duration), 1.0f);
        const auto arc = ((4.0f * u) * (1.0f - u));
        const auto rest = smoothstep(0.925f, 1.0f, u);
        const auto h = (0.149f + (0.078f * fract(((n * 0.75488f) + 0.89f))));
        const auto travel = (((0.406f + (0.5f * a)) * u) * (2.0f - u));
        const auto rise = ((0.405f + (0.215f * b)) + metal::select(0.0f, 0.044f, burst));
        const auto center = (slot + float2((side * travel), (((0.3f + (0.024f * a)) * u) - (rise * arc))));
        const auto d = (p - center);
        if (((abs(d.x) > ((h * 0.85f) + (arc * 0.068f))) || (abs(d.y) > ((h * 0.86f) + (arc * 0.022f))))) {
            continue;
        }
        const auto phase = ((u * (12.0f + (8.0f * a))) + (b * 4.0f));
        const auto drift = (arc * float2((0.064f * sin(phase)), (0.016f * cos(phase))));
        const auto offset = rg_offset(launch);
        if (((p.y > (slot.y + offset.y)) && (u < 0.1f))) {
            continue;
        }
        const auto turn = (side * ((0.52f * sin(phase)) + ((u * (a - 0.34f)) * 5.2f)));
        const auto delta = (((d - drift) - offset) - float2(0.0f, ((h * 0.64f) * (1.0f - smoothstep(0.0f, 0.135f, u)))));
        ink = rg_over(ink, paper_sheet(delta, h, turn, phase, rest, 0.0f, u_rune));
    }
    if (((t >= 6.0f) && (t < 10.0f))) {
        const auto d = ((p - slot) - rg_offset(t));
        if ((((abs(d.x) < 0.19f) && (d.y <= 0.0f)) && (d.y > (-0.34f)))) {
            const auto strain = smoothstep(6.0f, 9.85f, t);
            const auto shake = (((0.085f + (0.23f * strain)) * sin((71.0f * t))) + (0.09f * sin((107.0f * t))));
            const auto lift = (0.246f * smoothstep(6.0f, 6.22f, t));
            const auto delta = float2((d.x + (d.y * shake)), (((d.y - 0.154f) + lift) + (0.011f * sin((95.0f * t)))));
            ink = rg_over(ink, paper_sheet(delta, 0.27f, 0.0f, (t * 33.0f), 0.0f, 1.0f, u_rune));
        }
    }
    return ink;
}

float2 stapler_turn(float2 p, float angle) {
    const auto c = cos(angle);
    const auto s = sin(angle);
    return float2(((c * p.x) + (s * p.y)), ((c * p.y) - (s * p.x)));
}

float stapler_box(float2 p, float2 extent, float radius) {
    const auto d = ((abs(p) - extent) + float2(radius));
    return ((length(max(d, float2(0.0f))) + min(max(d.x, d.y), 0.0f)) - radius);
}

float4 stapler_paint(float d, float3 rgb, constant RuneShaderUniforms& u_rune) {
    const auto aa = (800.0f * rg_aa(u_rune));
    return rg_ink(rgb, (1.0f - smoothstep((-aa), aa, d)));
}

float stapler_glint(float x, float width) {
    const auto u = (x / width);
    return (1.0f / (1.0f + (u * u)));
}

float3 stapler_chrome(float x, float v) {
    const auto window = (stapler_glint(((x + (79.0f * v)) - 202.0f), 41.0f) + (0.8f * stapler_glint(((x + (94.0f * v)) + 83.0f), 78.0f)));
    const auto value = ((((0.23f + (0.41f * smoothstep(0.08f, 0.42f, v))) - (0.39f * smoothstep(0.48f, 0.54f, v))) + (0.32f * window)) + (0.61f * stapler_glint((v - 0.84f), 0.068f)));
    return (float3(0.91f, 0.97f, 1.0f) * value);
}

float4 stapler_base(float2 p, float closure, constant RuneShaderUniforms& u_rune) {
    const auto rubber = stapler_box((p + float2(0.0f, 14.0f)), float2(365.0f, 14.0f), 10.0f);
    const auto rim = ((0.065f + (0.067f * stapler_glint((p.y + 15.0f), 6.0f))) + (0.14f * stapler_glint((p.y + 20.0f), 1.7f)));
    auto col = stapler_paint(rubber, (float3(0.87f, 0.92f, 1.0f) * rim), u_rune);
    const auto deck = stapler_box((p + float2(0.0f, 35.0f)), float2(359.0f, 15.0f), 12.0f);
    const auto light = (smoothstep((-224.0f), 75.0f, p.x) * (1.0f - (0.72f * closure)));
    const auto red = (float3(0.4f, 0.014f, 0.035f) + ((float3(0.51f, 0.072f, 0.045f) * smoothstep(21.0f, 44.0f, (-p.y))) * (0.45f + (0.55f * light))));
    const auto gleam = (((0.23f * smoothstep(35.0f, 42.0f, (-p.y))) + (0.49f * stapler_glint((p.y + 42.0f), 1.3f))) * light);
    col = rg_over(col, stapler_paint(deck, (red + float3(gleam)), u_rune));
    const auto plate = stapler_box((p - float2(295.0f, (-51.0f))), float2(44.0f, 6.0f), 4.0f);
    const auto steel = stapler_chrome((p.x - 130.0f), ((p.y + 57.0f) / 12.0f));
    col = rg_over(col, stapler_paint(plate, (steel * (1.0f - (0.64f * closure))), u_rune));
    const auto lug = stapler_box(float2(((p.x + 275.0f) - (0.18f * (p.y + 126.0f))), (p.y + 90.0f)), float2(61.0f, 58.0f), 21.0f);
    const auto shade = (0.32f + (0.55f * stapler_glint((p.x + 300.0f), 25.0f)));
    return rg_over(col, stapler_paint(lug, ((float3(0.91f, 0.066f, 0.064f) * shade) + float3((0.18f * stapler_glint((lug + 5.0f), 2.2f)))), u_rune));
}

float4 stapler_arm(float2 p, float tilt, constant RuneShaderUniforms& u_rune) {
    const auto v = ((p.y - 17.0f) / 43.0f);
    const auto rail = stapler_box((p - float2(29.0f, 38.5f)), float2(292.0f, 21.5f), 5.0f);
    const auto shadow = (smoothstep((-222.0f), (-95.0f), p.x) * smoothstep(0.1f, 0.32f, v));
    const auto _r_metal = (stapler_chrome((p.x + (170.0f * tilt)), v) * (0.33f + (0.67f * shadow)));
    auto col = stapler_paint(rail, _r_metal, u_rune);
    const auto slot = stapler_box((p - float2(235.0f, 42.0f)), float2(25.0f, 4.0f), 3.5f);
    col = rg_over(col, stapler_paint(slot, float3(0.092f, 0.072f, 0.09f), u_rune));
    const auto driver = stapler_box((p - float2(299.0f, 43.0f)), float2(19.0f, 26.0f), 3.0f);
    col = rg_over(col, stapler_paint(driver, stapler_chrome(151.0f, ((p.x - 280.0f) / 38.0f)), u_rune));
    const auto arch = ((p.x - 151.0f) / 490.0f);
    const auto top = ((-87.0f) + ((48.0f * arch) * arch));
    const auto bottom = (24.0f + (15.0f * (1.0f - smoothstep((-248.0f), (-128.0f), p.x))));
    const auto h = ((bottom - top) * 0.5f);
    const auto q = float2(p.x, ((p.y - top) - h));
    const auto radius = mix(11.0f, 42.0f, (1.0f - smoothstep((-32.0f), 7.0f, p.y)));
    const auto d = stapler_box(q, float2(343.0f, h), min(radius, h));
    const auto depth = ((p.y - top) / (2.0f * h));
    const auto edge = smoothstep(319.0f, 343.0f, p.x);
    const auto diffuse = ((1.0f - smoothstep(0.32f, 1.02f, depth)) * (1.0f - (0.67f * edge)));
    auto enamel = mix(float3(0.39f, 0.008f, 0.031f), float3(0.993f, 0.086f, 0.071f), diffuse);
    const auto roll = ((((p.y - top) - 19.0f) + ((11.0f * arch) * arch)) + (15.0f * tilt));
    const auto strip = (stapler_glint(roll, 3.3f) * (0.22f + (0.51f * stapler_glint((p.x + 115.0f), 157.0f))));
    const auto soft = (stapler_glint((roll + 9.0f), 12.0f) * 0.27f);
    const auto sheen = stapler_glint((((p.x + 182.0f) + (p.y * 0.89f)) + (tilt * 260.0f)), 38.0f);
    enamel += ((float3(1.0f, 0.91f, 0.82f) * ((strip + soft) + (0.19f * sheen))) * diffuse);
    enamel += ((float3(0.57f, 0.38f, 0.33f) * stapler_glint((d + 4.0f), 1.9f)) * (0.28f + (0.69f * diffuse)));
    enamel *= (1.0f - (0.44f * smoothstep((-3.0f), 0.0f, d)));
    return rg_over(col, stapler_paint(d, enamel, u_rune));
}

float4 stapler_pin(float2 p, constant RuneShaderUniforms& u_rune) {
    const auto r = length(p);
    const auto ring = (float3(0.24f, 0.018f, 0.025f) + float3((0.36f * stapler_glint((r - 19.0f), 1.2f))));
    auto col = stapler_paint((r - 21.0f), ring, u_rune);
    const auto side = ((p.x + p.y) / 42.0f);
    const auto silver = (float3(0.92f, 0.97f, 1.0f) * ((0.61f - (0.53f * side)) + (0.33f * stapler_glint((r - 12.0f), 1.3f))));
    col = rg_over(col, stapler_paint((r - 15.5f), silver, u_rune));
    const auto cut = stapler_box(stapler_turn(p, (-0.58f)), float2(10.0f, 2.2f), 1.5f);
    return rg_over(col, stapler_paint(cut, float3(0.12f, 0.11f, 0.14f), u_rune));
}

float4 rg_stapler(float2 p, float t, constant RuneShaderUniforms& u_rune) {
    if (((t < 9.1f) || (abs(p.x) > 0.55f))) {
        return float4(0.0f);
    }
    const auto fall = clamp(((t - 9.1f) / 0.9f), 0.0f, 1.0f);
    const auto remaining = (1.0f - fall);
    const auto tilt = ((0.39f * remaining) * remaining);
    const auto plane = rg_floor(t);
    const auto height = (remaining * (0.7f + (0.085f * fall)));
    const auto origin = float2(((-0.069f) * remaining), (plane - height));
    const auto local = stapler_turn(((p - origin) * 1000.0f), tilt);
    auto col = float4(0.0f);
    if (((height < 0.26f) && (p.y > (plane - 0.06f)))) {
        const auto spread = (0.009f + (height * 0.19f));
        const auto mask = (1.0f - smoothstep(0.245f, (0.368f + spread), abs((p.x - 0.024f))));
        const auto blur = stapler_glint(((p.y - plane) - 0.004f), spread);
        col = rg_ink(float3(0.048f, 0.021f, 0.039f), ((((0.76f * blur) * mask) * smoothstep((-0.06f), (-0.01f), (p.y - plane))) * (1.0f - smoothstep(0.0f, 0.26f, height))));
    }
    if ((((abs(local.x) > 390.0f) || (local.y < (-346.0f))) || (local.y > 4.0f))) {
        return col;
    }
    const auto age = max((t - 10.0f), 0.0f);
    const auto release = max((age - 0.22f), 0.0f);
    const auto closure = ((smoothstep(0.0f, 0.078f, age) * exp(((-7.2f) * release))) * cos((22.0f * release)));
    const auto pivot = float2((-275.0f), (-126.0f));
    const auto angle = ((-0.134f) * (1.0f - closure));
    const auto arm = (pivot + stapler_turn((local - pivot), angle));
    col = rg_over(col, stapler_base(local, closure, u_rune));
    col = rg_over(col, stapler_arm((arm + float2(0.0f, 126.0f)), (tilt + angle), u_rune));
    return rg_over(col, stapler_pin((local - pivot), u_rune));
}

float debris_hash(float2 v) {
    const auto a = fract((v * float2(0.1031f, 0.11369f)));
    const auto b = (a + dot(a, (a.yx + 19.19f)));
    return fract(((b.x + b.y) * b.x));
}

float debris_noise(float2 p) {
    const auto q = floor(p);
    const auto f = fract(p);
    const auto w = ((f * f) * (3.0f - (2.0f * f)));
    const auto a = mix(debris_hash(q), debris_hash((q + float2(1.0f, 0.0f))), w.x);
    const auto b = mix(debris_hash((q + float2(0.0f, 1.0f))), debris_hash((q + 1.0f)), w.x);
    return mix(a, b, w.y);
}

float4 debris_vent(float2 p, float t) {
    const auto q = ((p - float2(0.23f, 0.65f)) - rg_offset(t));
    const auto h = (-q.y);
    if ((((abs(q.x) > 0.21f) || (h < (-0.012f))) || (h > 0.42f))) {
        return float4(0.0f);
    }
    const auto heat = smoothstep(6.4f, 9.8f, t);
    const auto swirl = debris_noise(((q * 19.0f) + float2(0.0f, (3.4f * t))));
    const auto drift = (h * ((0.24f + (0.16f * sin(((29.0f * h) - (4.2f * t))))) + (0.32f * (swirl - 0.5f))));
    const auto d = (abs((q.x - drift)) / (0.012f + (max(h, 0.0f) * 0.24f)));
    const auto opacity = (((smoothstep((-0.012f), 0.01f, h) * (1.0f - smoothstep(0.025f, (0.19f + (0.23f * heat)), h))) * (1.0f - smoothstep(0.04f, 1.0f, d))) * smoothstep(6.4f, 6.95f, t));
    return rg_ink(float3(0.23f, 0.24f, 0.27f), ((opacity * (0.12f + (0.46f * heat))) * (0.38f + swirl)));
}

float4 debris_toner(float2 p, float age) {
    const auto burst = (1.0f - exp(((-5.8f) * age)));
    const auto q = (p - float2(0.0f, (0.69f - (0.14f * age))));
    if (((((age >= 3.5f) || (abs(q.x) > (0.33f + (0.72f * burst)))) || (abs(q.y) > (0.19f + (0.58f * burst)))) || (p.y > 0.92f))) {
        return float4(0.0f);
    }
    const auto flow = ((q / (0.42f + burst)) + float2(0.0f, (0.034f * age)));
    const auto curl = debris_noise(((flow * 8.0f) + 13.7f));
    const auto uv = ((flow * 20.0f) + float2((curl * 1.9f), sin(((curl * 5.0f) + age))));
    const auto billow = (((debris_noise(uv) * 0.57f) + (debris_noise((uv * 2.13f)) * 0.29f)) + (debris_noise((uv * 5.43f)) * 0.14f));
    const auto flank = float2(((abs(q.x) - 0.13f) - (0.29f * burst)), (q.y + (0.08f * burst)));
    const auto wing = length((flank / float2((0.11f + (0.25f * burst)), (0.075f + (0.18f * burst)))));
    const auto core = length(((q + float2(0.0f, (0.18f * burst))) / float2((0.18f + (0.13f * burst)), (0.1f + (0.24f * burst)))));
    const auto d = ((min(wing, (core + smoothstep(0.24f, 1.36f, age))) - ((billow - 0.5f) * 0.81f)) - ((curl - 0.5f) * 0.36f));
    const auto grain = debris_hash(floor((flow * 650.0f)));
    const auto density = ((1.0f - smoothstep(0.36f, 1.18f, d)) * (1.0f - smoothstep(0.88f, 0.92f, p.y)));
    const auto light = clamp(((((0.52f - q.y) - (0.46f * q.x)) - (billow * 0.57f)) + (0.28f * d)), 0.0f, 1.0f);
    const auto soot = mix(float3(0.026f, 0.024f, 0.039f), float3(0.46f, 0.48f, 0.53f), (light * light));
    const auto fade = ((1.0f - smoothstep(0.3f, 3.5f, age)) / (1.0f + (0.62f * age)));
    return rg_ink((soot + ((grain - 0.5f) * 0.068f)), ((density * fade) * (0.79f + (grain * 0.23f))));
}

float4 debris_chip(float2 q, float2 sun, float seed, float aa) {
    const auto notch = (0.27f - (abs(((q.x - seed) + 0.5f)) * 1.7f));
    const auto top = ((((-q.y) - 0.45f) + max(0.0f, notch)) + (q.x * 0.12f));
    const auto bottom = ((q.y - 0.42f) + (q.x * (0.35f - (seed * 0.5f))));
    const auto side = max(((q.x + (q.y * 0.53f)) - 0.83f), (((-q.x) - (q.y * 0.31f)) - 0.83f));
    const auto d = max(side, max(top, bottom));
    const auto bevel = smoothstep((-0.16f), (-0.04f), d);
    auto normal = float2(0.0f, _rune_sign(q.y));
    if ((side > max(top, bottom))) {
        normal = float2(_rune_sign(q.x), 0.0f);
    }
    const auto face = (((0.78f + (0.14f * sun.x)) + (0.09f * seed)) - (0.09f * q.y));
    const auto shade = mix(face, (0.6f + (0.52f * dot(sun, normal))), bevel);
    const auto fleck = (0.053f * debris_hash(floor((q * 35.0f))));
    const auto plastic = (float3(1.0f, 0.944f, 0.8f) * (shade + fleck));
    return rg_ink(plastic, (1.0f - smoothstep((-aa), aa, d)));
}

float4 debris_metal(float2 q, float2 sun, bool spring, float aa) {
    const auto wave = sin((17.5f * q.x));
    auto d = max(((abs(q.y) - 0.15f) - (0.042f * wave)), (abs(q.x) - 0.78f));
    auto band = (q.y * 6.0f);
    if (spring) {
        band = ((q.y - (0.31f * wave)) * 11.0f);
        d = max(((abs(band) * 0.09f) - 0.091f), (abs(q.x) - 0.9f));
    } else {
        const auto head = max((abs((q.x + 0.68f)) - 0.17f), (abs(q.y) - 0.38f));
        if ((head < d)) {
            band = (q.y * 2.6f);
            d = max(head, min((0.065f - abs(q.y)), ((-q.x) - 0.69f)));
        }
    }
    const auto shine = exp((((-17.0f) * (band - (0.38f * sun.y))) * (band - (0.38f * sun.y))));
    const auto steel = ((float3(0.36f, 0.4f, 0.46f) * (1.0f - (0.53f * abs(band)))) + (0.69f * shine));
    return rg_ink(steel, (1.0f - smoothstep((-aa), aa, d)));
}

float4 rg_debris(float2 p, float t, constant RuneShaderUniforms& u_rune) {
    if (((t < 6.4f) || (p.y > 0.95f))) {
        return float4(0.0f);
    }
    if ((t < 10.0f)) {
        return debris_vent(p, t);
    }
    const auto age = (t - 10.0f);
    auto color = debris_toner(p, age);
    const auto tau = ((0.29f * age) + (0.71f * max((age - 0.48f), 0.0f)));
    const auto x = abs(p.x);
    if ((((x > min(1.95f, (0.33f + (1.02f * tau)))) || (x < 0.018f)) || ((tau > 2.08f) && (p.y < 0.82f)))) {
        return color;
    }
    const auto direction = _rune_sign(p.x);
    const auto aa = rg_aa(u_rune);
    for (auto i = 0; (i < 26); i += 1) {
        const auto id = (float(i) + (31.0f * direction));
        const auto a = fract((id * 0.618034f));
        const auto b = fract(((id * 0.414214f) + 0.25f));
        const auto c = fract(((id * 0.754878f) + 0.67f));
        const auto ink = (i >= 12);
        const auto is_metal = ((i >= 8) && (i < 12));
        auto r = (0.018f + (a * 0.024f));
        if (is_metal) {
            r = (0.023f + (0.01f * a));
        }
        if (ink) {
            r = (0.003f + ((a * a) * 0.008f));
        }
        const auto speed = (0.24f + (0.76f * b));
        const auto start = (0.085f + (0.15f * c));
        if (((x < ((start - (1.4f * r)) - aa)) || (x > (((start + (tau * speed)) + (1.4f * r)) + aa)))) {
            continue;
        }
        const auto rise = (0.39f + (1.58f * fract((id * 0.56984f))));
        const auto y0 = (0.61f + (0.16f * b));
        const auto ground = (0.92f - (0.44f * r));
        const auto hit = sqrt(((rise * rise) + (6.4f * (ground - y0))));
        const auto flight = ((rise + hit) / 3.2f);
        const auto bounce = (metal::select(0.34f, 0.0f, ink) * hit);
        const auto first = clamp((tau - flight), 0.0f, (bounce / 1.6f));
        const auto second = clamp(((tau - flight) - (bounce / 1.6f)), 0.0f, (bounce * 0.22f));
        const auto travel = ((min(tau, flight) + (0.52f * first)) + (0.25f * second));
        const auto dx = (p.x - (direction * (start + (travel * speed))));
        if ((abs(dx) > ((1.4f * r) + aa))) {
            continue;
        }
        auto y = (y0 + (tau * ((1.6f * tau) - rise)));
        if ((tau >= flight)) {
            y = ((ground + (first * ((1.6f * first) - bounce))) + (second * ((1.6f * second) - (bounce * 0.352f))));
        }
        const auto delta = (float2(dx, (p.y - y)) / r);
        if ((abs(delta.y) > (1.4f + (aa / r)))) {
            continue;
        }
        if (ink) {
            const auto stretch = mix(1.0f, 2.25f, smoothstep((flight - 0.025f), flight, tau));
            const auto drop = (delta * float2((1.0f / stretch), stretch));
            const auto gloss = (1.0f - smoothstep(0.05f, 0.42f, length((drop + 0.32f))));
            color = rg_over(color, rg_ink((float3(0.022f, 0.018f, 0.039f) + (gloss * 0.48f)), (1.0f - smoothstep((0.59f - (aa / r)), (0.59f + (aa / r)), length(drop)))));
            continue;
        }
        const auto spin = (direction * (id + (travel * (9.0f + (14.0f * c)))));
        const auto rest = smoothstep((flight + (bounce * 0.61f)), (flight + (bounce * 0.845f)), tau);
        const auto end_spin = (direction * (id + ((flight + (0.38f * bounce)) * (9.0f + (14.0f * c)))));
        const auto angle = mix(spin, (3.141593f * round((end_spin / 3.141593f))), rest);
        const auto axis = float2(cos(angle), sin(angle));
        const auto perp = float2((-axis.y), axis.x);
        const auto q = float2(dot(delta, axis), dot(delta, perp));
        const auto light = float2((-0.6f), (-0.8f));
        const auto sun = float2(dot(light, axis), dot(light, perp));
        if (is_metal) {
            color = rg_over(color, debris_metal(q, sun, (i < 10), (aa / r)));
        } else {
            color = rg_over(color, debris_chip(q, sun, c, (aa / r)));
        }
    }
    return color;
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
    const auto size = max(u_rune.layer_size, float2(1.0f));
    const auto uv = (((in.uv * u_rune.pixel_size) - u_rune.layer_offset) / size);
    const auto aspect = (size.x / size.y);
    auto p = float2(((uv.x - 0.5f) * aspect), uv.y);
    const auto age = max((t - 10.0f), 0.0f);
    p += ((0.026f * exp(((-7.5f) * age))) * float2((0.65f * sin((92.0f * age))), sin((71.0f * age))));
    auto scene = rg_printer(p, t, u_rune);
    scene = rg_over(scene, rg_paper(p, t, u_rune));
    scene = rg_over(scene, rg_stapler(p, t, u_rune));
    scene = rg_over(scene, rg_debris(p, t, u_rune));
    const auto fade = (1.0f - smoothstep(14.25f, 15.0f, t));
    return rune_from_srgb(float4((scene.rgb / max(scene.a, 0.000001f)), (scene.a * fade)));
}

