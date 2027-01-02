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
