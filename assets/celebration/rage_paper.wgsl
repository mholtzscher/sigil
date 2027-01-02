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
