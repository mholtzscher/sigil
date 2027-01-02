#include <metal_stdlib>
using namespace metal;

constant float DRAG_K = 1.25f;
constant float TERM_V = 0.496f;
constant float TH_MIN = 0.12f;
constant float TH_MAX = 0.98f;
constant float N_B = 13.0f;
constant int N_BI = 13;
constant int N_A = 13;
constant float LAUNCH_T0 = 0.04f;
constant float LAUNCH_STEP = 0.085f;
constant float LAUNCH_JITTER = 0.014f;
constant float ANGLE_JITTER = 0.018f;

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

float hash01(uint n) {
    auto h = ((n * 2654435761u) + 97531u);
    h = (h ^ (h >> 13u));
    h = (h * 1274126177u);
    h = (h ^ (h >> 16u));
    return (float((h & 16777215u)) / 16777216.0f);
}

float3 palette(uint idx) {
    if ((idx == 0u)) {
        return float3(0.98f, 0.18f, 0.49f);
    }
    if ((idx == 1u)) {
        return float3(0.08f, 0.79f, 0.94f);
    }
    if ((idx == 2u)) {
        return float3(1.0f, 0.76f, 0.19f);
    }
    if ((idx == 3u)) {
        return float3(0.13f, 0.88f, 0.59f);
    }
    if ((idx == 4u)) {
        return float3(1.0f, 0.49f, 0.21f);
    }
    if ((idx == 5u)) {
        return float3(0.65f, 0.39f, 0.99f);
    }
    if ((idx == 6u)) {
        return float3(1.0f, 0.28f, 0.29f);
    }
    return float3(0.25f, 0.47f, 1.0f);
}

float nominal_speed(int b) {
    const auto f = clamp((float(b) / N_B), 0.0f, 1.0f);
    return ((2.02f - (0.37f * f)) + (0.1f * sin(((f * 12.0f) + 0.7f))));
}

float4 eval_piece(uint id, float sx, float ox, int a, int b, float t, float2 q, float aa) {
    auto result = float4(0.0f);
    if (((((a >= 0) && (a <= N_A)) && (b >= 0)) && (b <= N_BI))) {
        const auto h1 = hash01(((id * 3u) + 11u));
        const auto h2 = hash01(((id * 5u) + 23u));
        const auto h3 = hash01(((id * 7u) + 37u));
        const auto h4 = hash01(((id * 11u) + 53u));
        const auto h5 = hash01(((id * 13u) + 71u));
        const auto h6 = hash01(((id * 17u) + 97u));
        const auto h7 = hash01(((id * 19u) + 131u));
        const auto theta = (mix(TH_MIN, TH_MAX, (float(b) / N_B)) + ((h1 - 0.5f) * 0.036f));
        const auto speed = (nominal_speed(b) * (0.95f + (0.1f * h2)));
        const auto tau = ((LAUNCH_T0 + (float(a) * LAUNCH_STEP)) + ((h3 - 0.5f) * 0.028f));
        const auto s = (t - tau);
        if ((s >= 0.0f)) {
            const auto adv = ((1.0f - exp(((-DRAG_K) * s))) / DRAG_K);
            const auto sway_amp = (0.006f + (0.016f * clamp((s / 1.4f), 0.0f, 1.0f)));
            const auto sway_x = (sin(((s * (2.1f + (2.3f * h4))) + (h4 * 39.0f))) * sway_amp);
            const auto sway_y = ((sin(((s * (2.7f + (1.9f * h5))) + (h5 * 51.0f))) * sway_amp) * 0.55f);
            const auto px = ((ox + (((sx * sin(theta)) * speed) * adv)) + sway_x);
            const auto py = (((1.03f - ((cos(theta) * speed) * adv)) + (TERM_V * (s - adv))) + sway_y);
            const auto dx = (q.x - px);
            const auto dy = (q.y - py);
            if ((((py < 1.045f) && (abs(dx) < (0.03f + (2.0f * aa)))) && (abs(dy) < (0.03f + (2.0f * aa))))) {
                const auto foil = smoothstep(0.32f, 0.54f, hash01(((id * 29u) + 173u)));
                const auto flutter = sin(((s * (3.1f + (h6 * 2.4f))) + (h1 * 19.0f)));
                const auto roll = (((h3 * 6.2831f) + ((s * ((h4 * 2.0f) - 1.0f)) * (2.8f + (3.2f * h2)))) + (0.42f * flutter));
                const auto pitch = (1.22f * sin(((h6 * 6.2831f) + ((s * ((h5 * 2.0f) - 1.0f)) * (2.2f + (2.6f * h6))))));
                const auto rot = (((h4 * 6.2831f) + ((s * ((h6 * 2.0f) - 1.0f)) * (1.2f + (1.8f * h3)))) + (0.23f * flutter));
                const auto cr = cos(rot);
                const auto sr = sin(rot);
                const auto lx = ((dx * cr) + (dy * sr));
                const auto ly = (((-dx) * sr) + (dy * cr));
                const auto hw = ((0.0135f + (0.0045f * h1)) * cos(pitch));
                const auto u = clamp((lx / hw), (-1.0f), 1.0f);
                const auto bend = ((0.45f + (0.55f * h5)) * metal::select((-1.0f), 1.0f, (h2 > 0.5f)));
                const auto twist = ((h6 - 0.5f) * 1.35f);
                const auto bow = (((0.0046f * bend) * sin(roll)) * ((u * u) - 0.4f));
                const auto offset_y = ((ly - bow) - (((0.001f * sin(pitch)) * cos(roll)) * u));
                const auto local_roll = (roll + (twist * u));
                const auto face = cos(local_roll);
                const auto hh = ((0.0047f + (0.003f * h2)) * sqrt((0.016f + ((0.984f * face) * face))));
                const auto cov = (smoothstep((-aa), aa, (hw - abs(lx))) * smoothstep((-aa), aa, (hh - abs(offset_y))));
                if ((cov > 0.001f)) {
                    const auto v = clamp((offset_y / hh), (-1.0f), 1.0f);
                    const auto fold = (smoothstep((-0.16f), 0.16f, (((u + (0.18f * v)) + h4) - 0.5f)) - 0.5f);
                    const auto tilt = ((pitch + (bend * ((0.74f * u) + (0.52f * fold)))) + ((0.16f * twist) * v));
                    const auto bank = (local_roll + (0.22f * v));
                    const auto along = float3(cos(tilt), 0.0f, (-sin(tilt)));
                    const auto across = float3((sin(tilt) * sin(bank)), cos(bank), (cos(tilt) * sin(bank)));
                    const auto normal = float3((sin(tilt) * cos(bank)), (-sin(bank)), (cos(tilt) * cos(bank)));
                    const auto key = float3((((-0.42f) * cr) - (0.64f * sr)), ((0.42f * sr) - (0.64f * cr)), 0.644f);
                    const auto half_dir = normalize((key + float3(0.0f, 0.0f, 1.0f)));
                    const auto diffuse = abs(dot(normal, key));
                    const auto ax = dot(along, half_dir);
                    const auto ay = dot(across, half_dir);
                    const auto streak = exp(((((-mix(6.0f, 52.0f, foil)) * ax) * ax) - ((3.2f * ay) * ay)));
                    const auto sheen = exp(((((-9.0f) * ax) * ax) - ((1.8f * ay) * ay)));
                    const auto rim = (smoothstep(0.78f, 1.0f, abs(v)) * (0.2f + (0.8f * diffuse)));
                    const auto pigment = palette(min(uint((h7 * 8.0f)), 7u));
                    const auto base = mix(pigment, float3(1.0f, 0.94f, 0.88f), (0.04f + ((0.22f * h3) * h3)));
                    const auto fill = (float3(0.54f, 0.56f, 0.66f) - float3((0.16f * foil)));
                    const auto body = (base * (fill + (float3(0.54f, 0.51f, 0.43f) * diffuse)));
                    // The foil catches a second, cool strip light as it turns away from the key.
                    const auto reflected = 2.0f * normal.z * normal.xy;
                    const auto band = reflected.x * sr + reflected.y * cr - 0.62f;
                    const auto kicker = exp(-90.0f * band * band) * foil;
                    const auto shine = mix(0.12f, 0.84f, foil) * streak + foil * (0.29f * sheen + 0.19f * rim);
                    const auto col = body + mix(base, float3(1.0f, 0.986f, 0.95f), 0.68f) * shine + float3(0.41f, 0.56f, 0.74f) * kicker;
                    result = float4(min(col, float3(1.0f)), cov);
                }
            }
        }
    }
    return result;
}

float4 eval_cannon(uint cannon, float t, float2 q, float aspect, float aa) {
    auto acc = float4(0.0f);
    const auto sx = metal::select((-1.0f), 1.0f, (cannon == 0u));
    const auto ox = metal::select((aspect - 0.045f), 0.045f, (cannon == 0u));
    const auto rel = float2((q.x - ox), (q.y - 1.03f));
    const auto paper_r = sqrt((((0.018f + aa) * (0.018f + aa)) + ((0.0115f + aa) * (0.0115f + aa))));
    for (auto a = 0; (a <= N_A); a++) {
        const auto s_nom = (t - (LAUNCH_T0 + (float(a) * LAUNCH_STEP)));
        if (((s_nom + LAUNCH_JITTER) < 0.0f)) {
            continue;
        }
        const auto s_ref = max(s_nom, 0.0f);
        const auto adv_ref = ((1.0f - exp(((-DRAG_K) * s_ref))) / DRAG_K);
        const auto w = float2(rel.x, (rel.y - (TERM_V * (s_ref - adv_ref))));
        const auto r_w = length(w);
        const auto adv_lo = max((adv_ref - LAUNCH_JITTER), 0.0f);
        const auto adv_hi = min((adv_ref + LAUNCH_JITTER), (1.0f / DRAG_K));
        const auto sway_amp = (0.006f + (0.016f * clamp(((s_ref + LAUNCH_JITTER) / 1.4f), 0.0f, 1.0f)));
        const auto err = ((((TERM_V * LAUNCH_JITTER) + (sway_amp * 1.15f)) + paper_r) + 0.001f);
        if (((r_w > ((2.226f * adv_hi) + err)) || (r_w < ((1.4725f * adv_lo) - err)))) {
            continue;
        }
        auto th_lo = TH_MIN;
        auto th_hi = TH_MAX;
        if ((r_w > err)) {
            const auto phi = atan2((sx * w.x), (-w.y));
            const auto dphi = asin(clamp((err / r_w), 0.0f, 1.0f));
            th_lo = ((phi - dphi) - ANGLE_JITTER);
            th_hi = ((phi + dphi) + ANGLE_JITTER);
            if (((th_hi < TH_MIN) || (th_lo > TH_MAX))) {
                continue;
            }
        }
        const auto b_lo = clamp((int(floor((((th_lo - TH_MIN) / (TH_MAX - TH_MIN)) * N_B))) - 1), 0, N_BI);
        const auto b_hi = clamp((int(ceil((((th_hi - TH_MIN) / (TH_MAX - TH_MIN)) * N_B))) + 1), 0, N_BI);
        for (auto b = b_lo; (b <= b_hi); b++) {
            const auto vn = nominal_speed(b);
            if (((r_w > (((vn * 1.05f) * adv_hi) + err)) || (r_w < (((vn * 0.95f) * adv_lo) - err)))) {
                continue;
            }
            const auto id = (((((cannon * 37u) + uint((a + 64))) * 131u) + (uint((b + 64)) * 17u)) + 7001u);
            const auto piece = eval_piece(id, sx, ox, a, b, t, q, aa);
            if ((piece.a > 0.001f)) {
                const auto wgt = (piece.a * (1.0f - acc.a));
                acc = float4((acc.rgb + (piece.rgb * wgt)), (acc.a + wgt));
            }
        }
    }
    return acc;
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
    const auto uv = (((in.uv * u_rune.pixel_size) - u_rune.layer_offset) / u_rune.layer_size);
    auto out_col = float4(0.0f);
    if (((t >= 0.0f) && (t <= 4.0f))) {
        const auto fade = (smoothstep(0.0f, 0.05f, t) * (1.0f - smoothstep(3.05f, 3.9f, t)));
        if ((fade > 0.001f)) {
            const auto aspect = (u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0f));
            const auto aa = (0.85f / max(u_rune.layer_size.y, 1.0f));
            const auto q = float2((uv.x * aspect), uv.y);
            const auto c0 = eval_cannon(0u, t, q, aspect, aa);
            const auto c1 = eval_cannon(1u, t, q, aspect, aa);
            // Both cannons already carry premultiplied coverage. Fade the composite once.
            const auto over = (c0 + c1 * (1.0f - c0.a)) * fade;
            if ((over.a > 0.001f)) {
                const auto straight = clamp((over.rgb / over.a), float3(0.0f), float3(1.0f));
                out_col = rune_from_srgb(float4(straight, over.a));
            }
        }
    }
    return out_col;
}

