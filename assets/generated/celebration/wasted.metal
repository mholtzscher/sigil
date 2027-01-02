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

float wasted_hash(float2 p) {
    auto q = fract((p * float2(0.1031f, 0.103f)));
    q = (q + dot(q, (q.yx + float2(33.33f))));
    return fract(((q.x + q.y) * q.x));
}

float wasted_letters(float2 p) {
    const auto y = p.y;
    const auto cap = (abs((y - 50.0f)) - 50.0f);
    const auto w = abs((p.x - 42.0f));
    const auto slit = ((abs(((w - 20.5f) + (0.041f * y))) - 10.0f) + (0.119f * y));
    const auto foot = (w - (0.153f * (y - 51.0f)));
    auto d = max(max(cap, ((w - 42.0f) + (0.096f * y))), (-min(slit, foot)));
    const auto a = abs((p.x - 120.0f));
    const auto gap = ((a - 0.55f) - (0.105f * y));
    const auto counter = max(gap, max((19.0f - y), (y - 58.0f)));
    const auto legs = max((gap - 0.7f), (77.0f - y));
    d = min(d, max(max(cap, ((a - 19.0f) - (0.145f * y))), (-min(counter, legs))));
    const auto s = (p.x - 188.0f);
    const auto shell_s = max(max(cap, (abs(s) - 30.0f)), (((abs(s) + cap) - 19.0f) * 0.707f));
    const auto upper = max(((-10.0f) - s), max((19.0f - y), ((y - 38.0f) - (0.23f * s))));
    const auto lower = max((s - 10.0f), max((y - 81.0f), ((62.0f + (0.23f * s)) - y)));
    d = min(d, max(shell_s, (-min(upper, lower))));
    const auto tx = abs((p.x - 253.0f));
    const auto bar = max((tx - 30.0f), max((y - 21.0f), (((tx + y) - 46.0f) * 0.707f)));
    d = min(d, max(cap, min(bar, (tx - 11.5f))));
    const auto e = (p.x - 288.0f);
    const auto ends = max(((-cap) - 20.0f), max((e - 56.0f), (((e - cap) - 71.0f) * 0.707f)));
    const auto middle = max((abs((y - 50.0f)) - 9.5f), ((e - 49.0f) + (0.18f * (y - 50.0f))));
    d = min(d, max(max((-e), cap), min((e - 21.0f), min(ends, middle))));
    const auto dx = (p.x - 349.0f);
    const auto bowl = max(max((-dx), (dx - 62.0f)), max(cap, (((dx + cap) - 47.0f) * 0.707f)));
    const auto hole = max(max((21.0f - dx), (dx - 41.0f)), max((cap + 19.0f), (((dx + cap) - 16.0f) * 0.707f)));
    return min(d, max(bowl, (-hole)));
}

float wasted_dust(float2 p, float age, float seed, float aa) {
    const auto flight = (1.0f - exp(((-age) * (3.5f + seed))));
    const auto span = float2((23.0f + (flight * (5.0f + seed))), (9.0f + (flight * (10.0f + seed))));
    const auto drift = float2(((age * (seed - 2.0f)) * 2.2f), (age * (1.8f + seed)));
    const auto grid = ((p - drift) / span);
    const auto cell = floor(grid);
    const auto id = (cell + float2((seed * 17.3f), 5.9f));
    const auto h = wasted_hash(id);
    const auto scatter = float2(wasted_hash((id + 4.7f)), wasted_hash((id + 21.2f)));
    const auto origin = ((cell + 0.2f) + (scatter * 0.6f));
    const auto band = abs((abs(origin.y) - 4.9f));
    if ((((abs(origin.x) > 9.0f) || (band > 2.7f)) || (h < 0.42f))) {
        return 0.0f;
    }
    const auto delta = ((grid - origin) * span);
    const auto axis = normalize(origin);
    const auto streak = max((abs(dot(delta, axis)) - ((1.9f * (1.0f - flight)) * h)), 0.0f);
    const auto r = length(float2(streak, dot(delta, float2((-axis.y), axis.x))));
    const auto size = (0.18f + ((0.59f * h) * h));
    const auto mote = (1.0f - smoothstep((size - aa), (size + aa), r));
    const auto glow = (0.29f * (1.0f - smoothstep(0.0f, (size * 3.7f), r)));
    return ((mote + glow) * (1.0f - smoothstep(0.15f, (0.6f + (4.6f * scatter.x)), age)));
}

float4 wasted_over(float4 base, float3 rgb, float opacity) {
    return mix(base, float4(rgb, 1.0f), clamp(opacity, 0.0f, 1.0f));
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
    if (((t <= 0.0f) || (t >= 6.0f))) {
        return rune_from_srgb(float4(0.0f));
    }
    const auto size = max(u_rune.layer_size, float2(1.0f));
    const auto px = (((in.uv * u_rune.pixel_size) - u_rune.layer_offset) - (0.5f * size));
    const auto age = max((t - 1.05f), 0.0f);
    const auto hit = (step(1.05f, t) * exp(((-age) * 14.0f)));
    const auto kick = (1.0f - smoothstep(0.03f, 0.3f, t));
    const auto shake = ((float2(sin((84.0f * t)), sin((109.0f * t))) * kick) * 0.055f);
    const auto lens = ((px / size) - shake);
    const auto radial = dot(lens, lens);
    const auto rim = smoothstep(0.035f, 0.45f, radial);
    const auto veil = smoothstep(0.1f, 0.96f, t);
    const auto tint = mix(float3(0.058f, 0.051f, 0.064f), float3(0.255f, 0.008f, 0.032f), rim);
    auto film = ((float4(tint, 1.0f) * veil) * (0.34f + (0.39f * rim)));
    const auto flash = (smoothstep(0.0f, 0.045f, t) * (1.0f - smoothstep(0.045f, 0.3f, t)));
    film = wasted_over(film, float3(1.0f, 0.98f, 0.95f), (flash * (0.1f + (0.24f * exp(((-radial) * 6.5f))))));
    if ((t > 0.88f)) {
        const auto unit = min((size.x / 553.0f), (size.y / 295.0f));
        const auto jolt = ((float2(sin((age * 96.0f)), sin((age * 79.0f))) * hit) * 4.6f);
        const auto pos = ((px / unit) - jolt);
        if (((age > 0.0f) && (abs(pos.y) < 205.0f))) {
            const auto dust = (wasted_dust(pos, age, 1.0f, (0.65f / unit)) + wasted_dust(pos, age, 3.0f, (0.65f / unit)));
            const auto heat = exp(((-age) * 1.65f));
            film = wasted_over(film, float3(1.0f, (0.32f + (0.42f * heat)), (0.17f + (0.29f * heat))), (dust * (0.52f + (0.48f * heat))));
        }
        const auto fall = clamp(((t - 0.88f) / 0.17f), 0.0f, 1.0f);
        const auto approach = (1.0f - (fall * fall));
        const auto zoom = ((1.0f + (0.54f * approach)) + (0.075f * smoothstep(1.05f, 5.0f, t)));
        const auto q = ((pos / zoom) + float2(0.0f, (14.0f * approach)));
        const auto p = float2(((q.x + (0.098f * q.y)) + 205.5f), (q.y + 50.0f));
        const auto aa = (0.68f / (unit * zoom));
        if (((abs(q.y) < 82.0f) && (abs(q.x) < 240.0f))) {
            const auto reveal = smoothstep(0.88f, 1.015f, t);
            const auto d = wasted_letters(p);
            const auto back = wasted_letters((p - float2(1.9f, 4.5f)));
            const auto shade = min(d, back);
            film = wasted_over(film, float3(0.024f, 0.005f, 0.012f), ((reveal * 0.53f) * (1.0f - smoothstep(0.0f, 17.0f, shade))));
            film = wasted_over(film, float3(0.065f, 0.004f, 0.015f), (reveal * (1.0f - smoothstep((1.5f - aa), (1.5f + aa), shade))));
            film = wasted_over(film, float3(0.32f, 0.014f, 0.039f), (reveal * (1.0f - smoothstep((-aa), aa, back))));
            if ((d < (aa + 1.0f))) {
                const auto tooth = wasted_hash(floor((p * 1.48f)));
                const auto fleck = wasted_hash(floor(float2((p.x * 0.51f), ((p.y + (p.x * 0.19f)) * 2.7f))));
                const auto wear = smoothstep(0.86f, 0.99f, ((0.55f * tooth) + (0.45f * fleck)));
                const auto edge = (d + (wear * 0.88f));
                const auto top = wasted_letters((p - float2(0.42f, 0.84f)));
                const auto glint = (smoothstep((-aa), aa, top) * (0.34f + (tooth * 0.3f)));
                auto ink = mix(float3(1.0f, 0.127f, 0.185f), float3(0.75f, 0.012f, 0.097f), smoothstep(0.0f, 106.0f, p.y));
                // Shade the bevel from the directional change in the letter distance.
                const auto slope = clamp((top - d) / 0.94f, -1.0f, 1.0f);
                const auto bevel = 1.0f - smoothstep(0.0f, 2.4f, abs(edge));
                ink *= (0.94f + tooth * 0.085f - 0.65f * wear) * (1.0f + 0.39f * slope * bevel);
                ink += float3(0.10f, 0.22f, 0.16f) * bevel * max(slope, 0.0f);
                ink += (float3(0.14f, 0.13f, 0.07f) * hit);
                ink = mix(ink, float3(1.0f, 0.64f, 0.47f), glint);
                film = wasted_over(film, ink, (reveal * (1.0f - smoothstep((-aa), aa, edge))));
            }
        }
    }
    const auto grain = (wasted_hash((floor(px) + (floor((t * 24.0f)) * float2(31.0f, 17.0f)))) - 0.5f);
    const auto rgb = ((film.rgb / max(film.a, 0.0001f)) + (grain * 0.056f));
    const auto fade = (1.0f - smoothstep(5.0f, 6.0f, t));
    return rune_from_srgb(float4(clamp(rgb, float3(0.0f), float3(1.0f)), (film.a * fade)));
}

