// Dimensions in thousandths of the viewport height, measured from the sole.
fn stapler_turn(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(c * p.x + s * p.y, c * p.y - s * p.x);
}

fn stapler_box(p: vec2<f32>, extent: vec2<f32>, radius: f32) -> f32 {
    let d = abs(p) - extent + vec2<f32>(radius);
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0) - radius;
}

fn stapler_paint(d: f32, rgb: vec3<f32>) -> vec4<f32> {
    let aa = 800.0 * rg_aa();
    return rg_ink(rgb, 1.0 - smoothstep(-aa, aa, d));
}

fn stapler_glint(x: f32, width: f32) -> f32 {
    let u = x / width;
    return 1.0 / (1.0 + u * u);
}

// Cool window reflections broken by the dark horizon on the rolled edge.
fn stapler_chrome(x: f32, v: f32) -> vec3<f32> {
    let window = stapler_glint(x + 79.0 * v - 202.0, 41.0)
        + 0.8 * stapler_glint(x + 94.0 * v + 83.0, 78.0);
    let value = 0.23 + 0.41 * smoothstep(0.08, 0.42, v)
        - 0.39 * smoothstep(0.48, 0.54, v) + 0.32 * window
        + 0.61 * stapler_glint(v - 0.84, 0.068);
    return vec3<f32>(0.91, 0.97, 1.0) * value;
}

fn stapler_base(p: vec2<f32>, closure: f32) -> vec4<f32> {
    let rubber = stapler_box(p + vec2<f32>(0.0, 14.0), vec2<f32>(365.0, 14.0), 10.0);
    let rim = 0.065 + 0.067 * stapler_glint(p.y + 15.0, 6.0)
        + 0.14 * stapler_glint(p.y + 20.0, 1.7);
    var col = stapler_paint(rubber, vec3<f32>(0.87, 0.92, 1.0) * rim);

    let deck = stapler_box(p + vec2<f32>(0.0, 35.0), vec2<f32>(359.0, 15.0), 12.0);
    let light = smoothstep(-224.0, 75.0, p.x) * (1.0 - 0.72 * closure);
    let red = vec3<f32>(0.40, 0.014, 0.035) + vec3<f32>(0.51, 0.072, 0.045)
        * smoothstep(21.0, 44.0, -p.y) * (0.45 + 0.55 * light);
    let gleam = (0.23 * smoothstep(35.0, 42.0, -p.y) + 0.49 * stapler_glint(p.y + 42.0, 1.3)) * light;
    col = rg_over(col, stapler_paint(deck, red + vec3<f32>(gleam)));

    let plate = stapler_box(p - vec2<f32>(295.0, -51.0), vec2<f32>(44.0, 6.0), 4.0);
    let steel = stapler_chrome(p.x - 130.0, (p.y + 57.0) / 12.0);
    col = rg_over(col, stapler_paint(plate, steel * (1.0 - 0.64 * closure)));

    let lug = stapler_box(vec2<f32>(p.x + 275.0 - 0.18 * (p.y + 126.0), p.y + 90.0),
        vec2<f32>(61.0, 58.0), 21.0);
    let shade = 0.32 + 0.55 * stapler_glint(p.x + 300.0, 25.0);
    return rg_over(col, stapler_paint(lug, vec3<f32>(0.91, 0.066, 0.064) * shade
        + vec3<f32>(0.18 * stapler_glint(lug + 5.0, 2.2))));
}

fn stapler_arm(p: vec2<f32>, tilt: f32) -> vec4<f32> {
    let v = (p.y - 17.0) / 43.0;
    let rail = stapler_box(p - vec2<f32>(29.0, 38.5), vec2<f32>(292.0, 21.5), 5.0);
    let shadow = smoothstep(-222.0, -95.0, p.x) * smoothstep(0.1, 0.32, v);
    let metal = stapler_chrome(p.x + 170.0 * tilt, v) * (0.33 + 0.67 * shadow);
    var col = stapler_paint(rail, metal);
    let slot = stapler_box(p - vec2<f32>(235.0, 42.0), vec2<f32>(25.0, 4.0), 3.5);
    col = rg_over(col, stapler_paint(slot, vec3<f32>(0.092, 0.072, 0.09)));
    let driver = stapler_box(p - vec2<f32>(299.0, 43.0), vec2<f32>(19.0, 26.0), 3.0);
    col = rg_over(col, stapler_paint(driver, stapler_chrome(151.0, (p.x - 280.0) / 38.0)));

    // The crown deepens toward the palm pad; the folded lip stays straight.
    let arch = (p.x - 151.0) / 490.0;
    let top = -87.0 + 48.0 * arch * arch;
    let bottom = 24.0 + 15.0 * (1.0 - smoothstep(-248.0, -128.0, p.x));
    let h = (bottom - top) * 0.5;
    let q = vec2<f32>(p.x, p.y - top - h);
    let radius = mix(11.0, 42.0, 1.0 - smoothstep(-32.0, 7.0, p.y));
    let d = stapler_box(q, vec2<f32>(343.0, h), min(radius, h));
    let depth = (p.y - top) / (2.0 * h);
    let edge = smoothstep(319.0, 343.0, p.x);
    let diffuse = (1.0 - smoothstep(0.32, 1.02, depth)) * (1.0 - 0.67 * edge);
    var enamel = mix(vec3<f32>(0.39, 0.008, 0.031), vec3<f32>(0.993, 0.086, 0.071), diffuse);
    let roll = p.y - top - 19.0 + 11.0 * arch * arch + 15.0 * tilt;
    let strip = stapler_glint(roll, 3.3) * (0.22 + 0.51 * stapler_glint(p.x + 115.0, 157.0));
    let soft = stapler_glint(roll + 9.0, 12.0) * 0.27;
    let sheen = stapler_glint(p.x + 182.0 + p.y * 0.89 + tilt * 260.0, 38.0);
    enamel += vec3<f32>(1.0, 0.91, 0.82) * (strip + soft + 0.19 * sheen) * diffuse;
    enamel += vec3<f32>(0.57, 0.38, 0.33) * stapler_glint(d + 4.0, 1.9)
        * (0.28 + 0.69 * diffuse);
    enamel *= 1.0 - 0.44 * smoothstep(-3.0, 0.0, d);
    return rg_over(col, stapler_paint(d, enamel));
}

fn stapler_pin(p: vec2<f32>) -> vec4<f32> {
    let r = length(p);
    let ring = vec3<f32>(0.24, 0.018, 0.025) + vec3<f32>(0.36 * stapler_glint(r - 19.0, 1.2));
    var col = stapler_paint(r - 21.0, ring);
    let side = (p.x + p.y) / 42.0;
    let silver = vec3<f32>(0.92, 0.97, 1.0) * (0.61 - 0.53 * side
        + 0.33 * stapler_glint(r - 12.0, 1.3));
    col = rg_over(col, stapler_paint(r - 15.5, silver));
    let cut = stapler_box(stapler_turn(p, -0.58), vec2<f32>(10.0, 2.2), 1.5);
    return rg_over(col, stapler_paint(cut, vec3<f32>(0.12, 0.11, 0.14)));
}

fn rg_stapler(p: vec2<f32>, t: f32) -> vec4<f32> {
    if t < 9.1 || abs(p.x) > 0.55 {
        return vec4<f32>(0.0);
    }
    let fall = clamp((t - 9.1) / 0.9, 0.0, 1.0);
    let remaining = 1.0 - fall;
    let tilt = 0.39 * remaining * remaining;
    let plane = rg_floor(t);
    let height = remaining * (0.70 + 0.085 * fall);
    let origin = vec2<f32>(-0.069 * remaining, plane - height);
    let local = stapler_turn((p - origin) * 1000.0, tilt);
    var col = vec4<f32>(0.0);
    if height < 0.26 && p.y > plane - 0.06 {
        let spread = 0.009 + height * 0.19;
        let mask = 1.0 - smoothstep(0.245, 0.368 + spread, abs(p.x - 0.024));
        let blur = stapler_glint(p.y - plane - 0.004, spread);
        col = rg_ink(vec3<f32>(0.048, 0.021, 0.039), 0.76 * blur * mask
            * smoothstep(-0.06, -0.01, p.y - plane) * (1.0 - smoothstep(0.0, 0.26, height)));
    }
    if abs(local.x) > 390.0 || local.y < -346.0 || local.y > 4.0 {
        return col;
    }

    // Drive the nose into the anvil, then release the spring as the lid gives way.
    let age = max(t - 10.0, 0.0);
    let release = max(age - 0.22, 0.0);
    let closure = smoothstep(0.0, 0.078, age) * exp(-7.2 * release) * cos(22.0 * release);
    let pivot = vec2<f32>(-275.0, -126.0);
    let angle = -0.134 * (1.0 - closure);
    let arm = pivot + stapler_turn(local - pivot, angle);
    col = rg_over(col, stapler_base(local, closure));
    col = rg_over(col, stapler_arm(arm + vec2<f32>(0.0, 126.0), tilt + angle));
    return rg_over(col, stapler_pin(local - pivot));
}
