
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

// Invert the curved trajectories once per pixel, then look up only
// the local stars of each shell. Distances are in overlay heights.
fn hash1(n: f32) -> f32 {
    let x = fract(n * 0.1031);
    let y = x * (x + 33.33);
    return fract(y * (y + y));
}

fn shell(
    r: f32,
    angle: f32,
    tau: f32,
    reach: f32,
    count: f32,
    seed: f32,
    tint: vec3<f32>,
) -> vec3<f32> {
    if (r > reach * 1.16 + 0.028) {
        return vec3<f32>(0.0);
    }
    let sector = fract(angle + seed * 0.217) * count;
    let id = floor(sector) + seed * 71.3;
    let speed = hash1(id);
    let heat = hash1(id * 2.13);
    let jitter = hash1(id * 4.71);
    let behind = reach * (0.61 + 0.55 * speed) - r;
    let tail = reach * (0.26 + 0.55 * hash1(id * 7.91));
    if (behind < -0.028 || behind > tail + 0.018) {
        return vec3<f32>(0.0);
    }
    let local = fract(sector) - 0.5;
    let lateral = (local + 0.73 * (jitter - 0.5)) * 6.2831853 * r / count;
    let edge = 1.0 - smoothstep(0.30, 0.50, abs(local));
    let age = max(behind, 0.0) / max(tail, 0.001);
    let burn = 1.0 - smoothstep(0.53 + heat * 0.74, 1.56, tau);
    let light = edge * burn * (0.55 + heat * 0.65)
        * (0.87 + 0.13 * sin(31.0 * tau + id));

    // Short white exposure streak inside a saturated envelope.
    let along = behind - clamp(behind, 0.0, 0.008 * exp(-tau));
    let d2 = lateral * lateral + along * along;
    let core = exp(-d2 / 0.0000038);
    let halo = 0.88 * exp(-d2 / 0.000024) + 0.23 * exp(-d2 / 0.00016);

    // Cinders drift outward more slowly than the burning star.
    let cell = r / (0.006 + jitter * 0.006) - tau * (3.0 + 5.0 * speed) + heat;
    // Keep the filament continuous across cinder cells.
    let index = floor(cell - 0.5);
    let grain = mix(hash1(index * 3.73 + id), hash1((index + 1.0) * 3.73 + id),
        smoothstep(0.0, 1.0, fract(cell - 0.5)));
    let offset = lateral + (grain - 0.5) * min(age, 1.0) * 0.012;
    let gap = fract(cell) - 0.5;
    let fleck = exp(-gap * gap * 18.0 - offset * offset / 0.0000024);
    let filament = exp(-lateral * lateral / 0.0000016);
    let haze = exp(-lateral * lateral / 0.000030);
    let cooling = smoothstep(0.0, 0.004, behind) * (1.0 - smoothstep(0.0, 1.0, age));
    let ember = mix(tint, vec3<f32>(1.0, 0.43, 0.09), min(age * 1.25, 1.0));
    let trail = ember * (filament * 0.63 + haze * 0.25) * (0.25 + grain)
        + vec3<f32>(1.0, 0.83, 0.54) * fleck * grain * grain * 2.9;
    return light * (vec3<f32>(1.0, 0.97, 0.88) * core * 1.95 + tint * halo + cooling * trail);
}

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
    let reach = scale * 0.71 * (1.0 - exp(-0.94 * tau));
    let fall = 0.09 * tau * tau;
    let pos = p - ctr;
    let bounds = reach * 1.16 + 0.03;
    let nearest = pos - vec2<f32>(0.0, clamp(pos.y, 0.0, fall * 1.35));
    if (dot(nearest, nearest) > bounds * bounds) {
        return vec3<f32>(0.0);
    }

    // Older parts of the trail record earlier positions on the arc.
    // Estimate flight time from radius, then refine after removing fall.
    let inv = 1.0 / max(reach, 0.001);
    let u = min(length(pos - vec2<f32>(0.0, fall)) * inv, 1.16);
    let v = min(length(pos - vec2<f32>(0.0, fall * u * u)) * inv, 1.16);
    let d = pos - vec2<f32>(0.0, fall * v * v);
    let r = length(d);
    let angle = atan2(d.y, d.x + 0.000001) * 0.15915494;
    let outer = shell(r, angle, tau, reach, 49.0, seed, tint);
    let middle = shell(r, angle, tau, reach * 0.84, 37.0, seed + 21.0, tint);
    let inner = shell(r, angle, tau, reach * 0.54, 41.0, seed + 40.0, inner_tint);

    let ignition = exp(-tau * 8.0);
    let flash = vec3<f32>(1.0, 0.93, 0.76) * 2.6 * exp(-r / 0.013)
        + inner_tint * 0.86 * exp(-r / (0.029 + 0.13 * tau));
    let life_fade = 1.0 - smoothstep(0.95, life, tau);
    // Residual smoke catches the burst, drifting upward as the sparks fall.
    let cloud = pos + vec2<f32>(0.026, 0.058) * tau;
    let swirl = sin(53.0 * cloud.y + seed + 2.3 * sin(32.0 * cloud.x + tau));
    let billow = 0.66 + 0.19 * swirl + 0.15 * sin(67.0 * cloud.x + 2.6 * swirl);
    let span = 0.025 + 0.29 * reach;
    let scatter = exp(-dot(cloud, cloud) / (span * span)) * billow * smoothstep(0.0, 0.16, tau);
    let smoke = mix(tint, inner_tint, 0.35) * scatter * 0.24 * exp(-1.26 * tau);
    return (outer + middle * 0.83 + inner + flash * ignition + smoke) * life_fade;
}

// Evaluate the launch path at each spark's height so the trail stays
// behind as the head turns.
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
    let behind = p.y - mix(1.04, ctr.y, ease);
    let u = clamp((1.04 - p.y) / (1.04 - ctr.y), 0.0, ease);
    let x = mix(from_x, ctr.x, u) + sin(u * 7.0 + seed) * 0.008 * (1.0 - u);
    let dx = p.x - x;
    if (abs(dx) > 0.06 || behind < -0.06 || behind > 0.56) {
        return vec3<f32>(0.0);
    }
    let d2 = dx * dx + behind * behind;
    let hot = vec3<f32>(1.0, 0.95, 0.78);
    let amber = vec3<f32>(1.0, 0.49, 0.08);
    let head = hot * 2.2 * exp(-d2 / 0.000011)
        + amber * (0.95 * exp(-d2 / 0.000065) + 0.32 * exp(-d2 / 0.00047));
    let cell = p.y * 115.0 - tau * 5.0 + seed;
    let grain = hash1(floor(cell) + seed * 67.1);
    let offset = dx + (grain - 0.5) * behind * 0.16;
    let gap = fract(cell) - 0.5;
    let sparks = exp(-offset * offset / 0.000003 - gap * gap * 14.0);
    let trail = hot * sparks * grain * 2.1
        + amber * (0.85 * exp(-dx * dx / 0.000004) + 0.29 * exp(-dx * dx / 0.000052));
    return head + trail * smoothstep(0.0, 0.004, behind) * exp(-behind * 8.5);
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

