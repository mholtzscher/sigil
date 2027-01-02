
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

// Confetti cannons from the two bottom corners (4 s effect).
//
// A few hundred paper and foil strips are shot high at staggered launch times,
// tumble under linear drag, then flutter down at the drag terminal speed.
// Every pixel enumerates all 14 launch slots (a) per cannon exactly: an
// inverse age/angle estimate has two solutions near the arc apex (the same
// point is passed ascending and descending), so rounding it to nearby
// slots dropped descending pieces. Instead, per launch slot, a cheap
// radial bound and a conservative angular bound (see eval_cannon) reject
// only combinations that cannot reach the pixel, and the few angle slots
// (b) that pass are evaluated with the exact piece formula. Straight RGBA
// out via rune_from_srgb.

const DRAG_K: f32 = 1.25;
const TERM_V: f32 = 0.496;
const TH_MIN: f32 = 0.12;
const TH_MAX: f32 = 0.98;
const N_B: f32 = 13.0;
const N_BI: i32 = 13;
const N_A: i32 = 13;
const LAUNCH_T0: f32 = 0.04;
const LAUNCH_STEP: f32 = 0.085;
// Exact maxima of the per-piece jitter in eval_piece: |(h-0.5)*0.028|
// launch time, |(h-0.5)*0.036| fan angle. The bounds below use these
// closed values, so they cover every hash outcome.
const LAUNCH_JITTER: f32 = 0.014;
const ANGLE_JITTER: f32 = 0.018;

fn hash01(n: u32) -> f32 {
    var h = n * 2654435761u + 97531u;
    h = h ^ (h >> 13u);
    h = h * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0x00ffffffu) / 16777216.0;
}

fn palette(idx: u32) -> vec3<f32> {
    if (idx == 0u) { return vec3<f32>(0.98, 0.18, 0.49); }
    if (idx == 1u) { return vec3<f32>(0.08, 0.79, 0.94); }
    if (idx == 2u) { return vec3<f32>(1.00, 0.76, 0.19); }
    if (idx == 3u) { return vec3<f32>(0.13, 0.88, 0.59); }
    if (idx == 4u) { return vec3<f32>(1.00, 0.49, 0.21); }
    if (idx == 5u) { return vec3<f32>(0.65, 0.39, 0.99); }
    if (idx == 6u) { return vec3<f32>(1.00, 0.28, 0.29); }
    return vec3<f32>(0.25, 0.47, 1.00);
}

fn nominal_speed(b: i32) -> f32 {
    let f = clamp(f32(b) / N_B, 0.0, 1.0);
    return 2.02 - 0.37 * f + 0.10 * sin(f * 12.0 + 0.7);
}

fn eval_piece(id: u32, sx: f32, ox: f32, a: i32, b: i32, t: f32, q: vec2<f32>, aa: f32) -> vec4<f32> {
    var result = vec4<f32>(0.0);
    if (a >= 0 && a <= N_A && b >= 0 && b <= N_BI) {
        let h1 = hash01(id * 3u + 11u);
        let h2 = hash01(id * 5u + 23u);
        let h3 = hash01(id * 7u + 37u);
        let h4 = hash01(id * 11u + 53u);
        let h5 = hash01(id * 13u + 71u);
        let h6 = hash01(id * 17u + 97u);
        let h7 = hash01(id * 19u + 131u);
        let theta = mix(TH_MIN, TH_MAX, f32(b) / N_B) + (h1 - 0.5) * 0.036;
        let speed = nominal_speed(b) * (0.95 + 0.10 * h2);
        let tau = LAUNCH_T0 + f32(a) * LAUNCH_STEP + (h3 - 0.5) * 0.028;
        let s = t - tau;
        // No age cutoff: pieces are still visible (and fading) past 3.6 s.
        if (s >= 0.0) {
            let adv = (1.0 - exp(-DRAG_K * s)) / DRAG_K;
            let sway_amp = 0.006 + 0.016 * clamp(s / 1.4, 0.0, 1.0);
            let sway_x = sin(s * (2.1 + 2.3 * h4) + h4 * 39.0) * sway_amp;
            let sway_y = sin(s * (2.7 + 1.9 * h5) + h5 * 51.0) * sway_amp * 0.55;
            let px = ox + sx * sin(theta) * speed * adv + sway_x;
            let py = 1.03 - cos(theta) * speed * adv + TERM_V * (s - adv) + sway_y;
            let dx = q.x - px;
            let dy = q.y - py;
            if (py < 1.045 && abs(dx) < 0.030 + 2.0 * aa && abs(dy) < 0.030 + 2.0 * aa) {
                let foil = smoothstep(0.32, 0.54, hash01(id * 29u + 173u));
                let flutter = sin(s * (3.1 + h6 * 2.4) + h1 * 19.0);
                let roll = h3 * 6.2831 + s * (h4 * 2.0 - 1.0) * (2.8 + 3.2 * h2) + 0.42 * flutter;
                let pitch = 1.22 * sin(h6 * 6.2831 + s * (h5 * 2.0 - 1.0) * (2.2 + 2.6 * h6));
                let rot = h4 * 6.2831 + s * (h6 * 2.0 - 1.0) * (1.2 + 1.8 * h3) + 0.23 * flutter;
                let cr = cos(rot);
                let sr = sin(rot);
                let lx = dx * cr + dy * sr;
                let ly = -dx * sr + dy * cr;

                // Project a bowed strip with a twist along its length. Keep the
                // centreline within 0.0038, leaving 0.0077 for either edge.
                let hw = (0.0135 + 0.0045 * h1) * cos(pitch);
                let u = clamp(lx / hw, -1.0, 1.0);
                let bend = (0.45 + 0.55 * h5) * select(-1.0, 1.0, h2 > 0.5);
                let twist = (h6 - 0.5) * 1.35;
                let bow = 0.0046 * bend * sin(roll) * (u * u - 0.4);
                let offset_y = ly - bow - 0.001 * sin(pitch) * cos(roll) * u;
                let local_roll = roll + twist * u;
                let face = cos(local_roll);
                let hh = (0.0047 + 0.003 * h2) * sqrt(0.016 + 0.984 * face * face);
                let cov = smoothstep(-aa, aa, hw - abs(lx)) * smoothstep(-aa, aa, hh - abs(offset_y));
                if (cov > 0.001) {
                    // Rotate the overhead light into the folded strip's frame.
                    let v = clamp(offset_y / hh, -1.0, 1.0);
                    let fold = smoothstep(-0.16, 0.16, u + 0.18 * v + h4 - 0.5) - 0.5;
                    let tilt = pitch + bend * (0.74 * u + 0.52 * fold) + 0.16 * twist * v;
                    let bank = local_roll + 0.22 * v;
                    let along = vec3<f32>(cos(tilt), 0.0, -sin(tilt));
                    let across = vec3<f32>(sin(tilt) * sin(bank), cos(bank), cos(tilt) * sin(bank));
                    let normal = vec3<f32>(sin(tilt) * cos(bank), -sin(bank), cos(tilt) * cos(bank));
                    let key = vec3<f32>(-0.42 * cr - 0.64 * sr, 0.42 * sr - 0.64 * cr, 0.644);
                    let half_dir = normalize(key + vec3<f32>(0.0, 0.0, 1.0));
                    let diffuse = abs(dot(normal, key));
                    // Two-sided reflection, narrow along the curl and broad
                    // across it. Paper scatters the same light more widely.
                    let ax = dot(along, half_dir);
                    let ay = dot(across, half_dir);
                    let streak = exp(-mix(6.0, 52.0, foil) * ax * ax - 3.2 * ay * ay);
                    let sheen = exp(-9.0 * ax * ax - 1.8 * ay * ay);
                    let rim = smoothstep(0.78, 1.0, abs(v)) * (0.2 + 0.8 * diffuse);
                    let pigment = palette(min(u32(h7 * 8.0), 7u));
                    let base = mix(pigment, vec3<f32>(1.0, 0.94, 0.88), 0.04 + 0.22 * h3 * h3);
                    let fill = vec3<f32>(0.54, 0.56, 0.66) - vec3<f32>(0.16 * foil);
                    let body = base * (fill + vec3<f32>(0.54, 0.51, 0.43) * diffuse);
                    // The foil catches a second, cool strip light as it turns away from the key.
                    let reflected = 2.0 * normal.z * normal.xy;
                    let band = reflected.x * sr + reflected.y * cr - 0.62;
                    let kicker = exp(-90.0 * band * band) * foil;
                    let shine = mix(0.12, 0.84, foil) * streak + foil * (0.29 * sheen + 0.19 * rim);
                    let col = body + mix(base, vec3<f32>(1.0, 0.986, 0.95), 0.68) * shine + vec3<f32>(0.41, 0.56, 0.74) * kicker;
                    result = vec4<f32>(min(col, vec3<f32>(1.0)), cov);
                }
            }
        }
    }
    return result;
}

// Exact per-launch-slot lookup. For launch slot a, write the piece centre
// relative to the cannon origin as
//   speed*adv(s)*u(theta) + (0, TERM_V*(s-adv(s))) + sway,
// with u(theta) = (sx*sin(theta), -cos(theta)). Subtracting the gravity
// term at the nominal slot age s_ref leaves, for a pixel q,
//   w = q - origin - (0, g(s_ref)) = L*u(theta) + e,
// where L = speed*adv(s) and e collects everything the nominal age does
// not know. Each part of e is bounded by its exact maximum:
//   - gravity drift: |s-s_ref| <= LAUNCH_JITTER and the gravity term is
//     TERM_V-Lipschitz, so <= TERM_V*LAUNCH_JITTER;
//   - sway: amplitude <= 0.006+0.016*clamp(s/1.4,0,1) at the oldest
//     possible age, vector norm <= amplitude*sqrt(1+0.55^2) < *1.15;
//   - paper extent: coverage > 0 needs the pixel within the rotated
//     rectangle expanded by aa, i.e. within sqrt((0.018+aa)^2 +
//     (0.0115+aa)^2) of the centre (the max half sizes), which also
//     covers eval_piece's stricter cov > 0.001 test.
// err is the sum of those maxima plus 1e-3 slack for float rounding, so
// |e| <= err for every piece that can light this pixel. Hence, with
// r = |w|:
//   - radial: L-e <= r <= L+e. Globally speed is in
//     [1.55, 2.12]*[0.95, 1.05] (nominal_speed's analytic range times the
//     hash factor), adv(s) is within LAUNCH_JITTER of adv(s_ref) since it
//     is 1-Lipschitz, giving [1.4725*adv_lo, 2.226*adv_hi] for L; per b
//     the tighter [0.95, 1.05]*nominal_speed(b)*[adv_lo, adv_hi] applies.
//     Outside those intervals (widened by err) the slot cannot reach q.
//   - angular: if r > err then w cannot be flipped past perpendicular
//     (|e| < r excludes an obtuse angle to u), so the angle of u differs
//     from atan2(sx*w.x, -w.y) by at most asin(err/r). Intersecting that
//     with theta's jitter interval around each b's nominal angle leaves
//     only a few b slots; the b range is widened by one slot each side.
//     If r <= err no angular rejection is made at all.
// Every rejection is therefore of a slot that provably cannot cover the
// pixel, and survivors are evaluated exactly, in a-then-b order.
fn eval_cannon(cannon: u32, t: f32, q: vec2<f32>, aspect: f32, aa: f32) -> vec4<f32> {
    var acc = vec4<f32>(0.0);
    let sx = select(-1.0, 1.0, cannon == 0u);
    let ox = select(aspect - 0.045, 0.045, cannon == 0u);
    let rel = vec2<f32>(q.x - ox, q.y - 1.03);
    let paper_r = sqrt((0.018 + aa) * (0.018 + aa) + (0.0115 + aa) * (0.0115 + aa));
    for (var a = 0; a <= N_A; a++) {
        let s_nom = t - (LAUNCH_T0 + f32(a) * LAUNCH_STEP);
        // Actual age is s_nom +/- LAUNCH_JITTER; skip only if even the
        // latest launch of this slot is still in the future.
        if (s_nom + LAUNCH_JITTER < 0.0) {
            continue;
        }
        let s_ref = max(s_nom, 0.0);
        let adv_ref = (1.0 - exp(-DRAG_K * s_ref)) / DRAG_K;
        let w = vec2<f32>(rel.x, rel.y - TERM_V * (s_ref - adv_ref));
        let r_w = length(w);
        let adv_lo = max(adv_ref - LAUNCH_JITTER, 0.0);
        let adv_hi = min(adv_ref + LAUNCH_JITTER, 1.0 / DRAG_K);
        let sway_amp = 0.006 + 0.016 * clamp((s_ref + LAUNCH_JITTER) / 1.4, 0.0, 1.0);
        let err = TERM_V * LAUNCH_JITTER + sway_amp * 1.15 + paper_r + 0.001;
        // Global radial bound for this launch slot.
        if (r_w > 2.226 * adv_hi + err || r_w < 1.4725 * adv_lo - err) {
            continue;
        }
        // Nominal fan angles theta_b that can reach this pixel.
        var th_lo = TH_MIN;
        var th_hi = TH_MAX;
        if (r_w > err) {
            let phi = atan2(sx * w.x, -w.y);
            let dphi = asin(clamp(err / r_w, 0.0, 1.0));
            th_lo = phi - dphi - ANGLE_JITTER;
            th_hi = phi + dphi + ANGLE_JITTER;
            if (th_hi < TH_MIN || th_lo > TH_MAX) {
                continue;
            }
        }
        let b_lo = clamp(i32(floor((th_lo - TH_MIN) / (TH_MAX - TH_MIN) * N_B)) - 1, 0, N_BI);
        let b_hi = clamp(i32(ceil((th_hi - TH_MIN) / (TH_MAX - TH_MIN) * N_B)) + 1, 0, N_BI);
        for (var b = b_lo; b <= b_hi; b++) {
            // Per-b radial bound with this slot's nominal speed.
            let vn = nominal_speed(b);
            if (r_w > vn * 1.05 * adv_hi + err || r_w < vn * 0.95 * adv_lo - err) {
                continue;
            }
            let id = (cannon * 37u + u32(a + 64)) * 131u + u32(b + 64) * 17u + 7001u;
            let piece = eval_piece(id, sx, ox, a, b, t, q, aa);
            if (piece.a > 0.001) {
                let wgt = piece.a * (1.0 - acc.a);
                acc = vec4<f32>(acc.rgb + piece.rgb * wgt, acc.a + wgt);
            }
        }
    }
    return acc;
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = rune_param(0u);
    let uv = (in.uv * u_rune.pixel_size - u_rune.layer_offset) / u_rune.layer_size;
    var out_col = vec4<f32>(0.0);
    if (t >= 0.0 && t <= 4.0) {
        let fade = smoothstep(0.0, 0.05, t) * (1.0 - smoothstep(3.05, 3.9, t));
        if (fade > 0.001) {
            let aspect = u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0);
            let aa = 0.85 / max(u_rune.layer_size.y, 1.0);
            let q = vec2<f32>(uv.x * aspect, uv.y);
            let c0 = eval_cannon(0u, t, q, aspect, aa);
            let c1 = eval_cannon(1u, t, q, aspect, aa);
            // Both cannons already carry premultiplied coverage. Fade the composite once.
            let over = (c0 + c1 * (1.0 - c0.a)) * fade;
            if (over.a > 0.001) {
                let straight = clamp(over.rgb / over.a, vec3<f32>(0.0), vec3<f32>(1.0));
                out_col = rune_from_srgb(vec4<f32>(straight, over.a));
            }
        }
    }
    return out_col;
}

