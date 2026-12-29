// Fireworks celebration: staggered rockets climb, then pink, gold and cyan
// chrysanthemum bursts expand, droop under gravity and fade before 5s.
// Analytic angular sectors only: no per-particle iteration, one atan2 per burst.

fn hash1(n: f32) -> f32 {
    return fract(sin(n) * 43758.5453123);
}

// One burst shell: discrete radial rays (angular sectors), each ray with its
// own hashed speed and brightness, a bright pinpoint head and a segmented,
// droplet-like trail behind it. Returns intensity for this shell.
fn shell(
    r: f32,
    ang01: f32,
    tau: f32,
    v0: f32,
    rays: f32,
    trail_len: f32,
    seed: f32,
    amp: f32,
) -> f32 {
    let drag: f32 = 0.85;
    let base_r: f32 = v0 * (1.0 - exp(-drag * tau)) / drag;
    let sector_f: f32 = ang01 * rays;
    let sector_id: f32 = floor(sector_f);
    let local: f32 = fract(sector_f) - 0.5;
    let hv: f32 = hash1(sector_id + seed * 131.7);
    let rad: f32 = base_r * (0.76 + 0.38 * hv);
    let behind: f32 = rad - r;
    let sector_bright: f32 = 0.55 + 0.65 * hash1(sector_id * 1.37 + seed * 57.3);
    // Lateral distance from this ray's centre line, in height units.
    let sector_angle: f32 = 6.2831853 / rays;
    let ang_lat: f32 = local * sector_angle * max(r, 0.02);
    let ray_width: f32 = 0.0028 + 0.20 * sector_angle * max(r, 0.02);
    let ray_profile: f32 = exp(-(ang_lat * ang_lat) / (ray_width * ray_width));
    // Droplets along the trail: radial cells with hashed brightness.
    let cell: f32 = floor(max(behind, 0.0) * 42.0 + hv * 17.0);
    let drop: f32 = 0.28 + 0.72 * hash1(cell * 3.71 + sector_id * 0.913 + seed);
    var trail: f32 = 0.0;
    if (behind >= 0.0) {
        trail = exp(-behind / trail_len) * drop;
    }
    let head_d: f32 = behind / 0.0085;
    let head: f32 = exp(-head_d * head_d);
    let twinkle: f32 = 0.84 + 0.16 * sin(tau * 22.0 + hv * 43.0);
    return amp * sector_bright * ray_profile * (trail * 0.62 + head * 1.15) * twinkle;
}

// Chrysanthemum burst at burst_t: an outer long-trail shell plus a denser,
// slower inner shell, over a brief white-hot flash. The whole burst sinks
// under gravity (same fall applied to every particle), so trails droop like willow.
fn burst(
    p: vec2<f32>,
    t: f32,
    burst_t: f32,
    ctr: vec2<f32>,
    tint: vec3<f32>,
    inner_tint: vec3<f32>,
    seed: f32,
    scale: f32,
) -> vec3<f32> {
    let tau: f32 = t - burst_t;
    let life: f32 = 1.7;
    if (tau < 0.0 || tau > life) {
        return vec3<f32>(0.0);
    }
    let fall: f32 = 0.09 * tau * tau;
    let d: vec2<f32> = p - vec2<f32>(ctr.x, ctr.y + fall);
    let r: f32 = length(d);
    if (r > 0.75 * scale) {
        return vec3<f32>(0.0);
    }
    let ang01: f32 = (atan2(d.y, d.x) + 3.14159265) * 0.15915494;
    let life_fade: f32 = 1.0 - smoothstep(0.95, life, tau);
    let outer: f32 = shell(r, ang01, tau, 0.60 * scale, 72.0, 0.20 * scale, seed, 0.85);
    let inner: f32 = shell(r, ang01, tau, 0.34 * scale, 48.0, 0.10 * scale, seed + 40.0, 1.0);
    let flash: f32 = exp(-r / (0.015 + 0.10 * tau)) * exp(-tau * 5.5);
    let col: vec3<f32> = tint * outer + inner_tint * inner
        + mix(tint, vec3<f32>(1.0), 0.55) * flash * 0.9;
    return col * life_fade;
}

// Ascending rocket: a bright head with a short halo and a segmented golden
// spark trail along its (slightly slanted) path from the bottom edge.
fn rocket(
    p: vec2<f32>,
    t: f32,
    launch_t: f32,
    burst_t: f32,
    from_x: f32,
    ctr: vec2<f32>,
    seed: f32,
) -> vec3<f32> {
    let tau: f32 = t - launch_t;
    let fly: f32 = burst_t - launch_t;
    if (tau < 0.0 || tau > fly) {
        return vec3<f32>(0.0);
    }
    let s: f32 = tau / fly;
    let ease: f32 = 1.0 - (1.0 - s) * (1.0 - s);
    var head_pos: vec2<f32> = vec2<f32>(
        mix(from_x, ctr.x, ease) + sin(s * 9.0 + seed) * 0.010 * (1.0 - s),
        mix(1.04, ctr.y, ease),
    );
    let dh: vec2<f32> = p - head_pos;
    let head_core: f32 = exp(-dot(dh, dh) / 0.000036);
    let head_halo: f32 = exp(-dot(dh, dh) / 0.000625);
    // Trail along the straight launch-to-head segment.
    let seg_a: vec2<f32> = vec2<f32>(from_x, 1.04);
    let seg_b: vec2<f32> = head_pos;
    let ab: vec2<f32> = seg_b - seg_a;
    let u: f32 = clamp(dot(p - seg_a, ab) / max(dot(ab, ab), 0.00001), 0.0, 1.0);
    let closest: vec2<f32> = seg_a + ab * u;
    let lat: vec2<f32> = p - closest;
    let cell: f32 = floor(u * 46.0 + seed);
    let flick: f32 = 0.35 + 0.65 * hash1(cell * 2.39 + floor(t * 18.0) * 0.37);
    let trail: f32 = exp(-dot(lat, lat) / 0.000100) * exp(-(1.0 - u) * 3.5) * flick;
    let col: vec3<f32> = mix(vec3<f32>(1.0, 0.62, 0.15), vec3<f32>(1.0, 0.90, 0.55), head_core);
    return col * (head_core * 1.2 + head_halo * 0.35 + trail * 0.8);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t: f32 = rune_param(0u);
    let local_px: vec2<f32> = in.uv * u_rune.pixel_size - u_rune.layer_offset;
    let uv: vec2<f32> = local_px / max(u_rune.layer_size, vec2<f32>(1.0));
    let aspect: f32 = u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0);
    let p: vec2<f32> = vec2<f32>(uv.x * aspect, uv.y);

    let pink: vec3<f32> = vec3<f32>(1.0, 0.26, 0.58);
    let pink_in: vec3<f32> = vec3<f32>(1.0, 0.62, 0.78);
    let gold: vec3<f32> = vec3<f32>(1.0, 0.70, 0.16);
    let gold_in: vec3<f32> = vec3<f32>(1.0, 0.88, 0.45);
    let cyan: vec3<f32> = vec3<f32>(0.22, 0.88, 1.0);
    let cyan_in: vec3<f32> = vec3<f32>(0.62, 0.97, 1.0);

    var acc: vec3<f32> = vec3<f32>(0.0);

    // Volley 1: launches at 0.05/0.30/0.60, bursts at 0.70/0.95/1.25, so the
    // 1.5s preview frame already shows three bursts plus a climbing rocket.
    acc += rocket(p, t, 0.05, 0.70, 0.22 * aspect, vec2<f32>(0.27 * aspect, 0.30), 1.0);
    acc += burst(p, t, 0.70, vec2<f32>(0.27 * aspect, 0.30), pink, pink_in, 1.0, 1.05);
    acc += rocket(p, t, 0.30, 0.95, 0.69 * aspect, vec2<f32>(0.74 * aspect, 0.22), 2.0);
    acc += burst(p, t, 0.95, vec2<f32>(0.74 * aspect, 0.22), gold, gold_in, 2.0, 1.0);
    acc += rocket(p, t, 0.60, 1.25, 0.48 * aspect, vec2<f32>(0.52 * aspect, 0.42), 3.0);
    acc += burst(p, t, 1.25, vec2<f32>(0.52 * aspect, 0.42), cyan, cyan_in, 3.0, 0.95);
    acc += rocket(p, t, 1.05, 1.65, 0.13 * aspect, vec2<f32>(0.16 * aspect, 0.48), 4.0);
    acc += burst(p, t, 1.65, vec2<f32>(0.16 * aspect, 0.48), gold, gold_in, 4.0, 0.85);

    // Volley 2.
    acc += rocket(p, t, 1.45, 2.10, 0.82 * aspect, vec2<f32>(0.86 * aspect, 0.40), 5.0);
    acc += burst(p, t, 2.10, vec2<f32>(0.86 * aspect, 0.40), pink, pink_in, 5.0, 1.0);
    acc += rocket(p, t, 1.85, 2.50, 0.34 * aspect, vec2<f32>(0.38 * aspect, 0.18), 6.0);
    acc += burst(p, t, 2.50, vec2<f32>(0.38 * aspect, 0.18), cyan, cyan_in, 6.0, 1.15);
    acc += rocket(p, t, 2.25, 2.85, 0.60 * aspect, vec2<f32>(0.64 * aspect, 0.52), 7.0);
    acc += burst(p, t, 2.85, vec2<f32>(0.64 * aspect, 0.52), gold, gold_in, 7.0, 0.9);
    acc += rocket(p, t, 2.65, 3.20, 0.19 * aspect, vec2<f32>(0.22 * aspect, 0.26), 8.0);
    acc += burst(p, t, 3.20, vec2<f32>(0.22 * aspect, 0.26), pink, pink_in, 8.0, 1.1);

    // Finale: a cyan pair and one large gold burst, all faded out by 4.92s.
    acc += rocket(p, t, 3.05, 3.55, 0.75 * aspect, vec2<f32>(0.78 * aspect, 0.30), 9.0);
    acc += burst(p, t, 3.55, vec2<f32>(0.78 * aspect, 0.30), cyan, cyan_in, 9.0, 1.0);
    acc += rocket(p, t, 3.35, 3.85, 0.47 * aspect, vec2<f32>(0.50 * aspect, 0.24), 10.0);
    acc += burst(p, t, 3.85, vec2<f32>(0.50 * aspect, 0.24), gold, gold_in, 10.0, 1.25);

    // Fade the whole show out before the 5s overlay expiry.
    let global_fade: f32 = 1.0 - smoothstep(4.25, 4.92, t);
    acc *= global_fade;

    let peak: f32 = max(acc.r, max(acc.g, acc.b));
    let alpha: f32 = clamp(peak, 0.0, 1.0);
    if (alpha <= 0.001) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let straight: vec3<f32> = clamp(acc / alpha, vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(straight, alpha));
}
