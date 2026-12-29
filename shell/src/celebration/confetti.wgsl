// Confetti cannons from the two bottom corners (4 s effect).
//
// A few hundred paper rectangles are shot high at staggered launch times,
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
    if (idx == 0u) { return vec3<f32>(0.96, 0.16, 0.58); }
    if (idx == 1u) { return vec3<f32>(0.05, 0.75, 0.95); }
    if (idx == 2u) { return vec3<f32>(1.00, 0.80, 0.05); }
    if (idx == 3u) { return vec3<f32>(0.35, 0.90, 0.20); }
    if (idx == 4u) { return vec3<f32>(1.00, 0.45, 0.05); }
    if (idx == 5u) { return vec3<f32>(0.55, 0.25, 0.95); }
    if (idx == 6u) { return vec3<f32>(0.95, 0.20, 0.25); }
    return vec3<f32>(0.18, 0.38, 1.00);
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
            if (py < 1.045 && abs(dx) < 0.055 && abs(dy) < 0.055) {
                let spin_ph = h6 * 6.2831 + s * (h5 * 2.0 - 1.0) * (2.2 + 2.6 * h6);
                let spin_ph2 = h3 * 6.2831 + s * (h4 * 2.0 - 1.0) * (1.8 + 2.2 * h2);
                let fore_x = 0.22 + 0.78 * abs(cos(spin_ph));
                let fore_y = 0.22 + 0.78 * abs(cos(spin_ph2));
                let hw = (0.0135 + 0.0045 * h1) * fore_x;
                let hh = (0.0085 + 0.0030 * h2) * fore_y;
                let rot = h4 * 6.2831 + s * (h6 * 2.0 - 1.0) * (1.2 + 1.8 * h3);
                let cr = cos(rot);
                let sr = sin(rot);
                let lx = dx * cr + dy * sr;
                let ly = -dx * sr + dy * cr;
                let cov = smoothstep(-aa, aa, hw - abs(lx)) * smoothstep(-aa, aa, hh - abs(ly));
                if (cov > 0.001) {
                    let facing = 0.5 + 0.5 * sin(spin_ph * 1.7 + spin_ph2);
                    let light = 0.55 + 0.50 * facing;
                    let glint = pow(0.5 + 0.5 * sin(spin_ph2 * 2.3 + spin_ph), 14.0) * 0.85;
                    let base = palette(min(u32(h7 * 8.0), 7u));
                    let col = clamp(base * light + vec3<f32>(glint), vec3<f32>(0.0), vec3<f32>(1.0));
                    result = vec4<f32>(col, cov);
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
            let m0 = vec4<f32>(c0.rgb * fade, c0.a * fade);
            let m1 = vec4<f32>(c1.rgb * fade, c1.a * fade);
            let w = m1.a * (1.0 - m0.a);
            let over = vec4<f32>(m0.rgb + m1.rgb * w, m0.a + w);
            if (over.a > 0.001) {
                let straight = clamp(over.rgb / over.a, vec3<f32>(0.0), vec3<f32>(1.0));
                out_col = rune_from_srgb(vec4<f32>(straight, over.a));
            }
        }
    }
    return out_col;
}
