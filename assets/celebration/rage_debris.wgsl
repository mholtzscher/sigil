fn debris_hash(v: vec2<f32>) -> f32 {
    let a = fract(v * vec2<f32>(0.1031, 0.11369));
    let b = a + dot(a, a.yx + 19.19);
    return fract((b.x + b.y) * b.x);
}

fn debris_noise(p: vec2<f32>) -> f32 {
    let q = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = mix(debris_hash(q), debris_hash(q + vec2<f32>(1.0, 0.0)), w.x);
    let b = mix(debris_hash(q + vec2<f32>(0.0, 1.0)), debris_hash(q + 1.0), w.x);
    return mix(a, b, w.y);
}

fn debris_vent(p: vec2<f32>, t: f32) -> vec4<f32> {
    let q = p - vec2<f32>(0.23, 0.65) - rg_offset(t);
    let h = -q.y;
    if (abs(q.x) > 0.21 || h < -0.012 || h > 0.42) {
        return vec4<f32>(0.0);
    }
    let heat = smoothstep(6.4, 9.8, t);
    let swirl = debris_noise(q * 19.0 + vec2<f32>(0.0, 3.4 * t));
    let drift = h * (0.24 + 0.16 * sin(29.0 * h - 4.2 * t) + 0.32 * (swirl - 0.5));
    let d = abs(q.x - drift) / (0.012 + max(h, 0.0) * 0.24);
    let opacity = smoothstep(-0.012, 0.01, h) * (1.0 - smoothstep(0.025, 0.19 + 0.23 * heat, h))
        * (1.0 - smoothstep(0.04, 1.0, d)) * smoothstep(6.4, 6.95, t);
    return rg_ink(vec3<f32>(0.23, 0.24, 0.27), opacity * (0.12 + 0.46 * heat) * (0.38 + swirl));
}

fn debris_toner(p: vec2<f32>, age: f32) -> vec4<f32> {
    let burst = 1.0 - exp(-5.8 * age);
    let q = p - vec2<f32>(0.0, 0.69 - 0.14 * age);
    if (age >= 3.5 || abs(q.x) > 0.33 + 0.72 * burst || abs(q.y) > 0.19 + 0.58 * burst || p.y > 0.92) {
        return vec4<f32>(0.0);
    }

    // Advect grain with two rolling banks and a taller central column.
    let flow = q / (0.42 + burst) + vec2<f32>(0.0, 0.034 * age);
    let curl = debris_noise(flow * 8.0 + 13.7);
    let uv = flow * 20.0 + vec2<f32>(curl * 1.9, sin(curl * 5.0 + age));
    let billow = debris_noise(uv) * 0.57 + debris_noise(uv * 2.13) * 0.29
        + debris_noise(uv * 5.43) * 0.14;
    let flank = vec2<f32>(abs(q.x) - 0.13 - 0.29 * burst, q.y + 0.08 * burst);
    let wing = length(flank / vec2<f32>(0.11 + 0.25 * burst, 0.075 + 0.18 * burst));
    let core = length((q + vec2<f32>(0.0, 0.18 * burst)) / vec2<f32>(0.18 + 0.13 * burst, 0.10 + 0.24 * burst));
    let d = min(wing, core + smoothstep(0.24, 1.36, age)) - (billow - 0.5) * 0.81 - (curl - 0.5) * 0.36;
    let grain = debris_hash(floor(flow * 650.0));
    let density = (1.0 - smoothstep(0.36, 1.18, d)) * (1.0 - smoothstep(0.88, 0.92, p.y));
    let light = clamp(0.52 - q.y - 0.46 * q.x - billow * 0.57 + 0.28 * d, 0.0, 1.0);
    let soot = mix(vec3<f32>(0.026, 0.024, 0.039), vec3<f32>(0.46, 0.48, 0.53), light * light);
    let fade = (1.0 - smoothstep(0.3, 3.5, age)) / (1.0 + 0.62 * age);
    return rg_ink(soot + (grain - 0.5) * 0.068, density * fade * (0.79 + grain * 0.23));
}

fn debris_chip(q: vec2<f32>, sun: vec2<f32>, seed: f32, aa: f32) -> vec4<f32> {
    let notch = 0.27 - abs(q.x - seed + 0.5) * 1.7;
    let top = -q.y - 0.45 + max(0.0, notch) + q.x * 0.12;
    let bottom = q.y - 0.42 + q.x * (0.35 - seed * 0.5);
    let side = max(q.x + q.y * 0.53 - 0.83, -q.x - q.y * 0.31 - 0.83);
    let d = max(side, max(top, bottom));
    let bevel = smoothstep(-0.16, -0.04, d);
    var normal = vec2<f32>(0.0, sign(q.y));
    if (side > max(top, bottom)) {
        normal = vec2<f32>(sign(q.x), 0.0);
    }
    let face = 0.78 + 0.14 * sun.x + 0.09 * seed - 0.09 * q.y;
    let shade = mix(face, 0.60 + 0.52 * dot(sun, normal), bevel);
    let fleck = 0.053 * debris_hash(floor(q * 35.0));
    let plastic = vec3<f32>(1.0, 0.944, 0.80) * (shade + fleck);
    return rg_ink(plastic, 1.0 - smoothstep(-aa, aa, d));
}

fn debris_metal(q: vec2<f32>, sun: vec2<f32>, spring: bool, aa: f32) -> vec4<f32> {
    let wave = sin(17.5 * q.x);
    var d = max(abs(q.y) - 0.15 - 0.042 * wave, abs(q.x) - 0.78);
    var band = q.y * 6.0;
    if (spring) {
        band = (q.y - 0.31 * wave) * 11.0;
        d = max(abs(band) * 0.09 - 0.091, abs(q.x) - 0.90);
    } else {
        let head = max(abs(q.x + 0.68) - 0.17, abs(q.y) - 0.38);
        if (head < d) {
            band = q.y * 2.6;
            d = max(head, min(0.065 - abs(q.y), -q.x - 0.69));
        }
    }
    let shine = exp(-17.0 * (band - 0.38 * sun.y) * (band - 0.38 * sun.y));
    let steel = vec3<f32>(0.36, 0.40, 0.46) * (1.0 - 0.53 * abs(band)) + 0.69 * shine;
    return rg_ink(steel, 1.0 - smoothstep(-aa, aa, d));
}

fn rg_debris(p: vec2<f32>, t: f32) -> vec4<f32> {
    if (t < 6.4 || p.y > 0.95) {
        return vec4<f32>(0.0);
    }
    if (t < 10.0) {
        return debris_vent(p, t);
    }
    let age = t - 10.0;
    var color = debris_toner(p, age);
    let tau = 0.29 * age + 0.71 * max(age - 0.48, 0.0);
    let x = abs(p.x);
    if (x > min(1.95, 0.33 + 1.02 * tau) || x < 0.018 || (tau > 2.08 && p.y < 0.82)) {
        return color;
    }
    let direction = sign(p.x);
    let aa = rg_aa();
    for (var i = 0; i < 26; i += 1) {
        let id = f32(i) + 31.0 * direction;
        let a = fract(id * 0.618034);
        let b = fract(id * 0.414214 + 0.25);
        let c = fract(id * 0.754878 + 0.67);
        let ink = i >= 12;
        let is_metal = i >= 8 && i < 12;
        var r = 0.018 + a * 0.024;
        if (is_metal) {
            r = 0.023 + 0.010 * a;
        }
        if (ink) {
            r = 0.003 + a * a * 0.008;
        }
        let speed = 0.24 + 0.76 * b;
        let start = 0.085 + 0.15 * c;
        if (x < start - 1.4 * r - aa || x > start + tau * speed + 1.4 * r + aa) {
            continue;
        }

        // Closed-form time to contact and two progressively shorter rebounds.
        let rise = 0.39 + 1.58 * fract(id * 0.56984);
        let y0 = 0.61 + 0.16 * b;
        let ground = 0.92 - 0.44 * r;
        let hit = sqrt(rise * rise + 6.4 * (ground - y0));
        let flight = (rise + hit) / 3.2;
        let bounce = select(0.34, 0.0, ink) * hit;
        let first = clamp(tau - flight, 0.0, bounce / 1.6);
        let second = clamp(tau - flight - bounce / 1.6, 0.0, bounce * 0.22);
        let travel = min(tau, flight) + 0.52 * first + 0.25 * second;
        let dx = p.x - direction * (start + travel * speed);
        if (abs(dx) > 1.4 * r + aa) {
            continue;
        }
        var y = y0 + tau * (1.6 * tau - rise);
        if (tau >= flight) {
            y = ground + first * (1.6 * first - bounce) + second * (1.6 * second - bounce * 0.352);
        }
        let delta = vec2<f32>(dx, p.y - y) / r;
        if (abs(delta.y) > 1.4 + aa / r) {
            continue;
        }
        if (ink) {
            let stretch = mix(1.0, 2.25, smoothstep(flight - 0.025, flight, tau));
            let drop = delta * vec2<f32>(1.0 / stretch, stretch);
            let gloss = 1.0 - smoothstep(0.05, 0.42, length(drop + 0.32));
            color = rg_over(color, rg_ink(vec3<f32>(0.022, 0.018, 0.039) + gloss * 0.48,
                1.0 - smoothstep(0.59 - aa / r, 0.59 + aa / r, length(drop))));
            continue;
        }
        let spin = direction * (id + travel * (9.0 + 14.0 * c));
        let rest = smoothstep(flight + bounce * 0.61, flight + bounce * 0.845, tau);
        let end_spin = direction * (id + (flight + 0.38 * bounce) * (9.0 + 14.0 * c));
        let angle = mix(spin, 3.141593 * round(end_spin / 3.141593), rest);
        let axis = vec2<f32>(cos(angle), sin(angle));
        let perp = vec2<f32>(-axis.y, axis.x);
        let q = vec2<f32>(dot(delta, axis), dot(delta, perp));
        let light = vec2<f32>(-0.6, -0.8);
        let sun = vec2<f32>(dot(light, axis), dot(light, perp));
        if (is_metal) {
            color = rg_over(color, debris_metal(q, sun, i < 10, aa / r));
        } else {
            color = rg_over(color, debris_chip(q, sun, c, aa / r));
        }
    }
    return color;
}
