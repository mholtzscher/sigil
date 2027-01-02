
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

// Moulded panels, measured from their centres.
fn printer_box(p: vec2<f32>, w: f32, h: f32, r: f32) -> f32 {
    let d = abs(p) - vec2<f32>(w - r, h - r);
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0) - r;
}

fn printer_fill(d: f32) -> f32 {
    let aa = 0.75 * rg_aa();
    return 1.0 - smoothstep(-aa, aa, d);
}

// The same five-row matrix shows job progress until the jam.
fn printer_lcd(p: vec2<f32>, t: f32, lamp: vec3<f32>) -> vec3<f32> {
    let grid = p / 0.007 + vec2<f32>(8.5, 2.5);
    let x = floor(grid.x);
    let y = floor(grid.y);
    var mark = 0.0;
    if (x >= 0.0 && x < 17.0 && y >= 0.0 && y < 5.0) {
        if (t < 6.0) {
            if (y >= 1.0 && y <= 3.0 && x < 17.0 * fract(t * 0.85)) {
                mark = 1.0;
            }
        } else if (x < 5.0) {
            if (y == 0.0 || (x == 3.0 && y < 4.0) || (y == 4.0 && x >= 1.0 && x <= 2.0) || (x == 0.0 && y == 3.0)) {
                mark = 1.0;
            }
        } else if (x >= 6.0 && x <= 10.0) {
            if ((y == 0.0 && abs(x - 8.0) < 2.0) || (y > 0.0 && abs(x - 8.0) == 2.0) || y == 2.0) {
                mark = 1.0;
            }
        } else if (x >= 12.0 && (abs(x - 14.0) == 2.0 || y + abs(x - 14.0) == 2.0)) {
            mark = 1.0;
        }
    }
    let cell = abs(fract(grid) - vec2<f32>(0.5));
    let dots = 1.0 - smoothstep(0.32, 0.54, max(cell.x, cell.y));
    let glass = lamp * (0.87 + p.y * 5.0 - dots * 0.05);
    let glare = 1.0 - smoothstep(-0.004, 0.001, p.y + p.x * 0.25);
    return mix(glass, vec3<f32>(0.075, 0.042, 0.038), mark * (0.53 + 0.47 * dots)) + vec3<f32>(0.09 * glare);
}

fn printer_controls(p: vec2<f32>, t: f32, base: vec3<f32>) -> vec3<f32> {
    let blink = smoothstep(-0.35, 0.15, sin((t - 6.0) * 15.0 + 1.5));
    let jam = smoothstep(5.94, 6.0, t);
    let power = (1.0 - smoothstep(10.0, 10.16, t)) * (1.0 - jam * 0.59 * (1.0 - blink));
    let ready = mix(vec3<f32>(0.55, 1.0, 0.58), vec3<f32>(1.0, 0.73, 0.16), smoothstep(4.1, 5.7, t));
    let lamp = mix(ready, vec3<f32>(1.18, 0.22, 0.09), jam) * power + vec3<f32>(0.075);
    let bezel = printer_box(p, 0.116, 0.046, 0.012);
    var c = mix(base, base * 1.3, printer_fill(bezel - 0.002));
    c = mix(c, base * 0.23, printer_fill(bezel));
    c = mix(c, vec3<f32>(0.26, 0.27, 0.27) - vec3<f32>(p.y * 2.0), printer_fill(bezel + 0.005));
    let lcd = p + vec2<f32>(0.029, 0.0);
    let window_d = printer_box(lcd, 0.068, 0.024, 0.004);
    c = mix(c, vec3<f32>(0.074, 0.068, 0.066), printer_fill(window_d - 0.005));
    if (window_d < 0.004) {
        c = mix(c, printer_lcd(lcd, t, lamp), printer_fill(window_d));
    }
    let led = vec2<f32>(abs(p.x - 0.074) - 0.014, p.y + 0.019);
    let hot = lamp * (0.25 + 0.95 * step(0.074, p.x));
    let d = length(led);
    c = mix(c, vec3<f32>(0.065), printer_fill(d - 0.010));
    c = mix(c, hot * (1.05 - led.y * 39.0), printer_fill(d - 0.007));
    c += hot * (0.36 / (1.0 + 5900.0 * d * d));
    let key_d = printer_box(p - vec2<f32>(0.074, 0.012), 0.022, 0.012, 0.005);
    c = mix(c, vec3<f32>(0.085), printer_fill(key_d - 0.003));
    c = mix(c, vec3<f32>(0.61, 0.63, 0.58) - vec3<f32>((p.y - 0.012) * 12.0), printer_fill(key_d));
    return c + lamp * (0.19 * jam * power * (1.0 - smoothstep(0.0, 0.055, window_d)));
}

fn printer_lid(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let q = vec2<f32>(p.x * (1.0 + (0.641 - p.y) * 1.55), p.y - 0.605);
    let well = printer_box(q, 0.229, 0.026, 0.011);
    var c = mix(base, base * 1.13, printer_fill(well - 0.002));
    c = mix(c, base * (0.66 + q.y * 9.0), printer_fill(well));
    let slot = printer_box(q, 0.216, 0.015, 0.006);
    c = mix(c, base * 0.31, printer_fill(slot - 0.003));
    let roller = abs(fract(q.x * 14.0 + 0.5) - 0.5);
    let rubber = 0.12 * (1.0 - smoothstep(0.001, 0.008, abs(q.y + 0.006)));
    let inside = vec3<f32>(0.067, 0.060, 0.062) + vec3<f32>(rubber * step(roller, 0.24));
    c = mix(c, inside, printer_fill(slot));
    return mix(c, base * 0.61, printer_fill(abs(abs(q.x) - 0.247) - 0.0013));
}

fn printer_drawer(p: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    let panel = printer_box(p, 0.252, 0.038, 0.009);
    var c = mix(base, base * 0.31, printer_fill(panel - 0.003));
    let bevel = 0.13 * smoothstep(0.031, 0.038, abs(p.y));
    c = mix(c, base * (1.03 - sign(p.y) * bevel), printer_fill(panel));
    let handle_d = printer_box(p + vec2<f32>(0.0, 0.006), 0.081, 0.019, 0.013);
    c = mix(c, base * 1.18, printer_fill(handle_d - 0.002));
    c = mix(c, base * (0.18 + 0.65 * smoothstep(-0.009, 0.014, p.y)), printer_fill(handle_d));
    let lip = printer_box(p + vec2<f32>(0.0, 0.021), 0.083, 0.006, 0.005);
    c = mix(c, base * (0.96 - 22.0 * (p.y + 0.021)), printer_fill(lip));
    let gauge = printer_box(p - vec2<f32>(0.214, 0.0), 0.007, 0.021, 0.004);
    return mix(c, mix(vec3<f32>(0.18), vec3<f32>(0.92, 0.48, 0.18), step(0.008, p.y)), printer_fill(gauge));
}

fn rg_printer(p: vec2<f32>, t: f32) -> vec4<f32> {
    if (p.y < 0.53 || abs(p.x) > 0.54) {
        return vec4<f32>(0.0);
    }
    let body_pos = p - rg_offset(t);
    let lid = rg_floor(t);
    let crush = (lid - 0.57) / 0.285;
    if (body_pos.y < lid - 0.006 - 0.064 * crush || body_pos.y > 0.99) {
        return vec4<f32>(0.0);
    }
    let footprint = vec2<f32>(max(abs(body_pos.x - 0.035) - 0.22 - 0.05 * crush, 0.0), (body_pos.y - 0.919) * 4.3);
    let shade = 0.42 * exp(-69.0 * dot(footprint, footprint));
    let contact = 0.62 * (1.0 - smoothstep(0.0, 0.034, length(footprint * vec2<f32>(0.4, 0.48))));
    let shadow = rg_ink(vec3<f32>(0.043, 0.026, 0.038), shade + contact);
    if (abs(body_pos.x) > 0.31 + 0.12 * crush || body_pos.y > 0.925) {
        return shadow;
    }

    // The centre follows the impact plane, the corners kick up and the
    // bent midsection pushes out over the rubber feet.
    let x = body_pos.x;
    let wing = max(abs(x) - 0.115, 0.0);
    let fold = wing * (0.112 + 0.063 * sin(64.0 * x) + 0.041 * sin(103.0 * x));
    let body_height = (0.92 - body_pos.y) / (0.92 - lid + crush * fold);
    let bulge = 1.0 + crush * (0.15 + 0.19 * (1.0 - abs(2.0 * body_height - 1.0)));
    let y = 0.92 - 0.35 * body_height;
    let q = vec2<f32>(x / max(1.0, bulge) + crush * 0.012 * sin(55.0 * y), y);
    let ax = abs(q.x);
    let taper = 0.43 * max(0.643 - y, 0.0) + 0.011 * smoothstep(0.786, 0.808, y);
    let shell_d = printer_box(vec2<f32>(ax + taper, y - 0.739), 0.305, 0.169, 0.019);
    let foot = printer_box(vec2<f32>(ax - 0.229, y - 0.905), 0.038, 0.015, 0.007);
    let under = rg_over(shadow, rg_ink(vec3<f32>(0.115, 0.108, 0.10), printer_fill(foot)));
    if (shell_d > 0.005) {
        return under;
    }

    // Warm key, cool falloff and a reflected strip on the rolled front edge.
    let roll = smoothstep(0.628, 0.663, y);
    let side = smoothstep(0.27, 0.306, ax + taper);
    let gleam = 1.0 - smoothstep(0.0, 0.009, abs(y - 0.636));
    let light = 1.04 - 0.33 * q.x - 0.155 * roll - 0.23 * (y - 0.57)
        + 0.14 * gleam - side * (0.135 + 0.125 * sign(q.x))
        - 0.26 * smoothstep(0.884, 0.91, y);
    var c = vec3<f32>(0.955, 0.917, 0.816) * light + vec3<f32>(0.0, 0.005, 0.052) * roll;
    if (y < 0.641) {
        c = printer_lid(q, c);
    } else if (y > 0.805) {
        c = printer_drawer(q - vec2<f32>(0.0, 0.854), c);
    } else if (q.x > -0.006) {
        c = printer_controls(q - vec2<f32>(0.142, 0.722), t, c);
    } else if (ax > 0.054 && ax < 0.266 && abs(y - 0.722) < 0.048) {
        let ridge = (fract((y - 0.722) / 0.014 + 0.5) - 0.5) * 0.014;
        let vent = printer_box(vec2<f32>(ax - 0.16, ridge), 0.099, 0.0036, 0.003);
        c = mix(c, c * 1.18, printer_fill(vent - 0.002));
        c = mix(c, c * (0.26 + 36.0 * ridge), printer_fill(vent));
    }
    // Contact shade beneath the overhanging lid and a cool edge on the moulding.
    let recess = max(y - 0.641, 0.0);
    let occlusion = smoothstep(0.638, 0.644, y) * exp(-recess * 96.0);
    let bevel = exp(-abs(shell_d + 0.003) * 510.0) * side;
    c = c * (1.0 - 0.22 * occlusion) + vec3<f32>(0.12, 0.15, 0.19) * bevel;
    let joint = abs(y - 0.797);
    c *= 0.98 - 0.5 * printer_fill(joint - 0.002) - 0.25 * (1.0 - smoothstep(0.0, 0.017, joint));
    if (crush > 0.0) {
        let zig = abs(fract(13.0 * y) - 0.5) * 0.037 + abs(fract(31.0 * y) - 0.5) * 0.015;
        let split_d = abs(ax - 0.101 - zig - (y - 0.57) * (0.23 + 0.15 * sign(q.x)));
        let fissure = min(split_d, abs(q.x + 0.038 + zig + (y - 0.68) * 0.26));
        let gap = crush * max(0.001, 0.012 - 0.034 * (y - 0.57));
        c *= 1.0 - crush * (0.25 + 0.21 * sin(58.0 * y + 11.0 * x));
        c = mix(c, vec3<f32>(0.96, 0.90, 0.79), crush * printer_fill(fissure - gap - 0.003));
        c = mix(c, vec3<f32>(0.086, 0.066, 0.058), crush * printer_fill(fissure - gap));
    }
    let grain = fract(52.982 * fract(dot(floor(q * 950.0), vec2<f32>(0.06711, 0.00584))));
    return rg_over(under, rg_ink(c + vec3<f32>((grain - 0.5) * 0.027), printer_fill(shell_d)));
}

// Distances in printed-page coordinates, from the upper left corner.
fn paper_box(q: vec2<f32>, w: f32, h: f32) -> f32 {
    return max(abs(q.x) - w, abs(q.y) - h);
}

fn paper_heading(q: vec2<f32>) -> f32 {
    let a = q - vec2<f32>(0.16, 0.15);
    let b = q - vec2<f32>(0.346, 0.15);
    let c = q - vec2<f32>(0.54, 0.15);
    let tee = min(paper_box(a, 0.023, 0.077),
                  paper_box(a + vec2<f32>(0.0, 0.061), 0.08, 0.016));
    let stem = paper_box(b + vec2<f32>(0.056, 0.0), 0.022, 0.077);
    let bowl = abs(paper_box(b + vec2<f32>(0.0, 0.026), 0.056, 0.034)) - 0.017;
    let bars = paper_box(vec2<f32>(c.x, min(abs(c.y), abs(abs(c.y) - 0.061))), 0.076, 0.016);
    let joins = paper_box(vec2<f32>(c.x - select(-0.055, 0.055, c.y > 0.0),
                                    abs(c.y) - 0.03), 0.021, 0.032);
    return min(tee, min(min(stem, bowl), min(bars, joins)));
}

fn paper_print(uv: vec2<f32>, aa: f32) -> vec3<f32> {
    let navy = vec3<f32>(0.095, 0.142, 0.205);
    var stock = vec3<f32>(0.994, 0.977, 0.914);
    if (uv.y < 0.25) {
        let id = paper_box(uv - vec2<f32>(0.81, 0.19), 0.105, 0.021);
        let glyph = min(paper_heading(uv), id);
        stock = mix(stock, navy, 1.0 - smoothstep(-aa, aa, glyph));
        // A red enamel wire clip crosses the top edge.
        let wire = abs(length(vec2<f32>(uv.x - 0.81, max(uv.y - 0.082, 0.0))) - 0.032);
        stock = mix(stock, vec3<f32>(0.83, 0.085, 0.025), 1.0 - smoothstep(0.007, 0.014 + aa, wire));
    } else if (abs(uv.x - 0.5) < 0.425 && uv.y < 0.93) {
        let row = (uv.y - 0.28) * 12.5;
        let rule = abs(fract(row + 0.5) - 0.5);
        let column = min(abs(uv.x - 0.224), abs(uv.x - 0.733));
        let lines = min(rule * 0.08, column);
        var density = 0.4 * (1.0 - smoothstep(0.002, 0.005 + aa, lines));
        let word = fract(uv.x * 8.0 + floor(row) * 0.37);
        // Filter the print in page coordinates as the folds compress it.
        let text_edge = max((abs(word - 0.39) - 0.39) / 8.0, (abs(fract(row) - 0.51) - 0.095) * 0.08);
        let strokes = sin(uv.x * 559.2) * (1.0 - smoothstep(0.002, 0.006, aa));
        density = mix(density, 0.46 + 0.15 * strokes, 1.0 - smoothstep(-aa, aa, text_edge));
        if (abs(uv.y - 0.278) < 0.012 || uv.y > 0.914) { density = 0.89; }
        stock = mix(stock, navy, density);
        // Slightly crooked rubber rejection stamp.
        let d = (uv - vec2<f32>(0.686, 0.695)) * vec2<f32>(0.74, 1.0);
        let ring = abs(length(d) - 0.107) - 0.009;
        let crossbar = max(abs(abs(d.x + 0.32 * d.y) - abs(d.y - 0.32 * d.x)) - 0.019,
                           length(d) - 0.077);
        stock = mix(stock, vec3<f32>(0.83, 0.065, 0.028),
                    0.91 * (1.0 - smoothstep(-aa, aa, min(ring, crossbar))));
    }
    return stock;
}

// Invert the sheet's projection. The traveling bend also turns the paper
// toward and away from the key light; the jam has sharp accordion creases.
fn paper_sheet(delta: vec2<f32>, height: f32, angle: f32, phase: f32,
               landed: f32, jam: f32) -> vec4<f32> {
    let cs = cos(angle);
    let sn = sin(angle);
    let v = delta / vec2<f32>(height, height * (1.0 - 0.87 * landed));
    let q = vec2<f32>(v.x * cs + v.y * sn, v.y * cs - v.x * sn);
    if (abs(q.y) > 0.66 || abs(q.x) > 0.58) { return vec4<f32>(0.0); }
    let roll = sin(phase);
    let width = 0.74 * (1.0 - (1.0 - jam) * 0.78 * roll * roll * roll * roll);
    let bend = phase + q.y * 5.7;
    let fold = fract(4.1 * q.y + 1.2 * abs(q.x + 0.08) + 0.13 * sin(phase));
    let pleat = 4.0 * abs(fold - 0.5) - 1.0;
    let span = width * (1.0 + 0.24 * roll * q.y + jam * (0.1 * pleat - 0.15));
    let x = (q.x - 0.042 * sin(bend) - jam * 0.033 * pleat) / span;
    let y = q.y - 0.068 * roll * (4.0 * x * x - 0.4) - jam * 0.045 * pleat;
    let edge = max((abs(x) - 0.5) * span, abs(y) - 0.5);
    let aa = rg_aa() / height;
    if (edge > 0.055 + aa) { return vec4<f32>(0.0); }
    let shadow = rg_ink(vec3<f32>(0.07, 0.055, 0.045),
                        (0.16 + 0.32 * landed) * (1.0 - smoothstep(-0.01, 0.054, edge)));
    if (edge > aa) { return shadow; }
    let tint = paper_print(vec2<f32>(x, y) + vec2<f32>(0.5), aa * (1.0 + 0.62 * jam + 2.0 * landed));
    let ridge = 0.16 * cos(bend) - 0.17 * x * roll;
    let crease = jam * (0.27 * pleat - 0.28 * smoothstep(0.47, 0.53, fold) - 0.26 * y);
    let light = 0.884 - 0.115 * y - 0.085 * x + ridge + crease;
    let rim = 0.1 * smoothstep(-0.017, 0.0, edge);
    let rgb = tint * (light + rim) + vec3<f32>(0.0, 0.021, 0.062) * (1.0 - light);
    return rg_over(shadow, rg_ink(rgb, 1.0 - smoothstep(-aa, aa, edge)));
}

fn rg_paper(p: vec2<f32>, t: f32) -> vec4<f32> {
    var ink = vec4<f32>(0.0);
    if (t < 3.0 || abs(p.x) > 1.16 || p.y > 1.03) { return ink; }
    let slot = vec2<f32>(0.0, 0.605);
    let count = select(16, 27, t >= 10.0);
    for (var i = 0; i < count; i += 1) {
        let burst = i >= 16;
        let n = f32(i);
        // Feed intervals contract from half a second to a few frames.
        let feed = 1.0 - n / 16.0;
        let launch = select(6.0 - 2.4 * feed * feed - 0.6 * feed, 10.0 + (n - 16.0) * 0.019, burst);
        if (t < launch) { break; }
        let a = fract(n * 0.618034 + 0.31);
        let b = fract(n * 0.414214 + 0.73);
        let side = select(-1.0, 1.0, fract(n * 0.5) > 0.0);
        let duration = select(1.64 + b, 2.8 + 1.27 * b, burst);
        let u = min((t - launch) / duration, 1.0);
        let arc = 4.0 * u * (1.0 - u);
        let rest = smoothstep(0.925, 1.0, u);
        let h = 0.149 + 0.078 * fract(n * 0.75488 + 0.89);
        let travel = (0.406 + 0.50 * a) * u * (2.0 - u);
        let rise = 0.405 + 0.215 * b + select(0.0, 0.044, burst);
        let center = slot + vec2<f32>(side * travel, (0.30 + 0.024 * a) * u - rise * arc);
        let d = p - center;
        if (abs(d.x) > h * 0.85 + arc * 0.068 || abs(d.y) > h * 0.86 + arc * 0.022) { continue; }
        let phase = u * (12.0 + 8.0 * a) + b * 4.0;
        let drift = arc * vec2<f32>(0.064 * sin(phase), 0.016 * cos(phase));
        let offset = rg_offset(launch);
        if (p.y > slot.y + offset.y && u < 0.1) { continue; }
        let turn = side * (0.52 * sin(phase) + u * (a - 0.34) * 5.2);
        let delta = d - drift - offset - vec2<f32>(0.0, h * 0.64 * (1.0 - smoothstep(0.0, 0.135, u)));
        ink = rg_over(ink, paper_sheet(delta, h, turn, phase, rest, 0.0));
    }
    if (t >= 6.0 && t < 10.0) {
        let d = p - slot - rg_offset(t);
        if (abs(d.x) < 0.19 && d.y <= 0.0 && d.y > -0.34) {
            let strain = smoothstep(6.0, 9.85, t);
            let shake = (0.085 + 0.23 * strain) * sin(71.0 * t) + 0.09 * sin(107.0 * t);
            let lift = 0.246 * smoothstep(6.0, 6.22, t);
            let delta = vec2<f32>(d.x + d.y * shake, d.y - 0.154 + lift + 0.011 * sin(95.0 * t));
            ink = rg_over(ink, paper_sheet(delta, 0.27, 0.0, t * 33.0, 0.0, 1.0));
        }
    }
    return ink;
}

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

// Corporate Rage. Coordinates are in layer heights, +y down, ground at 0.92.
fn rg_aa() -> f32 {
    return 1.0 / max(u_rune.layer_size.y, 1.0);
}

// All four layers composite in premultiplied sRGB.
fn rg_over(back: vec4<f32>, front: vec4<f32>) -> vec4<f32> {
    return front + back * (1.0 - front.a);
}

fn rg_ink(rgb: vec3<f32>, alpha: f32) -> vec4<f32> {
    let a = clamp(alpha, 0.0, 1.0);
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * a, a);
}

// Each layer applies this translation only to parts attached to the printer.
fn rg_offset(t: f32) -> vec2<f32> {
    let lift = 0.56 * (1.0 - smoothstep(0.1, 0.91, t));
    let settle = 0.014 * (smoothstep(0.91, 1.1, t) - smoothstep(0.68, 0.91, t));
    let motor = smoothstep(0.91, 1.1, t) * (1.0 - smoothstep(9.8, 9.96, t));
    let strength = 0.0007 + 0.012 * smoothstep(6.0, 9.8, t);
    let vibration = vec2<f32>(sin(71.0 * t), 0.48 * sin(103.0 * t));
    return vec2<f32>(0.0, lift + settle) + vibration * motor * strength;
}

// Printer lid contact plane, before translation.
fn rg_floor(t: f32) -> f32 {
    let age = max(t - 10.32, 0.0);
    let rebound = 0.008 * exp(-12.0 * age) * sin(34.0 * age);
    return mix(0.57, 0.855, smoothstep(10.0, 10.32, t)) - rebound;
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = rune_param(0u);
    let size = max(u_rune.layer_size, vec2<f32>(1.0));
    let uv = (in.uv * u_rune.pixel_size - u_rune.layer_offset) / size;
    let aspect = size.x / size.y;
    var p = vec2<f32>((uv.x - 0.5) * aspect, uv.y);
    let age = max(t - 10.0, 0.0);
    p += 0.026 * exp(-7.5 * age) * vec2<f32>(0.65 * sin(92.0 * age), sin(71.0 * age));

    var scene = rg_printer(p, t);
    scene = rg_over(scene, rg_paper(p, t));
    scene = rg_over(scene, rg_stapler(p, t));
    scene = rg_over(scene, rg_debris(p, t));
    let fade = 1.0 - smoothstep(14.25, 15.0, t);
    return rune_from_srgb(vec4<f32>(scene.rgb / max(scene.a, 0.000001), scene.a * fade));
}

