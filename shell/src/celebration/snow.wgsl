// Gentle drifting snow for the celebration overlay (6 s, representative
// frame at 3 s). Depth layers fall at different speeds with sway, near
// flakes stay soft and a far layer is rendered as faint bokeh discs.
// A sparse extra layer draws occasional detailed six-arm crystals.
// Elapsed seconds arrive as rune_param(0u); y grows downward.

fn hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453123);
}

fn dseg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

// One flake in the pixel's column for one depth layer. sub picks one of
// several flakes sharing the column, each with its own phase and size.
// feather near 1 gives a soft bokeh disc, near 0 a crisp flake.
fn flake_alpha(
    pa: vec2<f32>,
    t: f32,
    cols: f32,
    speed: f32,
    seed: f32,
    sub: f32,
    rad_base: f32,
    feather: f32,
    keep: f32,
    sway_amp: f32,
) -> f32 {
    let col = floor(pa.x * cols);
    let h1 = hash21(vec2<f32>(col, seed + sub * 19.7));
    if h1 > keep {
        return 0.0;
    }
    let h2 = hash21(vec2<f32>(col * 3.17 + sub * 7.3, seed * 1.71));
    let h3 = hash21(vec2<f32>(col * 7.13, seed + sub * 29.1 + 4.7));
    let cyc = fract(h2 + sub * 0.3333 + t * speed);
    let cy = -0.15 + 1.30 * cyc;
    let cx0 = (col + 0.18 + 0.64 * h3) / cols;
    let cx = cx0 + sway_amp * sin(t * (0.6 + 0.5 * h1) + h1 * 6.2831 + sub * 2.1);
    let rad = rad_base * (0.65 + 0.70 * h1);
    let dd = length(vec2<f32>(pa.x - cx, pa.y - cy));
    if dd > rad {
        return 0.0;
    }
    let shape = 1.0 - smoothstep(rad * (1.0 - feather), rad, dd);
    let wf = smoothstep(0.0, 0.05, cyc) * (1.0 - smoothstep(0.95, 1.0, cyc));
    return shape * wf;
}

// Detailed six-arm crystal: hexagonal symmetry folds the plane into one
// 60 degree sector, then a tapered main arm and three chevron branches
// are drawn as tapered strokes inside that sector.
fn crystal_alpha(pa: vec2<f32>, t: f32) -> f32 {
    let cols = 6.0;
    let col = floor(pa.x * cols);
    let h1 = hash21(vec2<f32>(col, 91.7));
    if h1 > 0.45 {
        return 0.0;
    }
    let h2 = hash21(vec2<f32>(col * 5.31, 17.3));
    let h3 = hash21(vec2<f32>(col * 9.77 + 3.1, 55.9));
    let cyc = fract(h2 + t * 0.028);
    let cy = -0.18 + 1.36 * cyc;
    let cx = (col + 0.25 + 0.50 * h3) / cols
        + 0.015 * sin(t * 0.35 + h1 * 6.2831);
    let rad = 0.032 + 0.030 * h3;
    let dvec = pa - vec2<f32>(cx, cy);
    if dot(dvec, dvec) > rad * rad * 1.5625 {
        return 0.0;
    }
    let rot = h2 * 6.2831 + t * 0.07;
    let cr = cos(rot);
    let sr = sin(rot);
    let rq = vec2<f32>(dvec.x * cr - dvec.y * sr, dvec.x * sr + dvec.y * cr) / rad;
    let rr = length(rq);
    let ang = abs(atan2(rq.y, rq.x));
    let sector = floor(ang / 1.0471976);
    let la = ang - sector * 1.0471976;
    let fa = select(la, 1.0471976 - la, la > 0.5235988);
    let pf = vec2<f32>(rr * cos(fa), rr * sin(fa));
    let wmain = mix(0.115, 0.030, clamp(pf.x, 0.0, 1.0));
    var total = 1.0 - smoothstep(
        wmain - 0.025,
        wmain + 0.025,
        dseg(pf, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0)),
    );
    let b1 = 1.0 - smoothstep(
        0.035,
        0.075,
        dseg(pf, vec2<f32>(0.34, 0.0), vec2<f32>(0.56, 0.23)),
    );
    let b2 = 1.0 - smoothstep(
        0.028,
        0.065,
        dseg(pf, vec2<f32>(0.55, 0.0), vec2<f32>(0.75, 0.18)),
    );
    let b3 = 1.0 - smoothstep(
        0.022,
        0.055,
        dseg(pf, vec2<f32>(0.73, 0.0), vec2<f32>(0.89, 0.12)),
    );
    total = max(total, max(b1, max(b2, b3)));
    total = max(total, (1.0 - smoothstep(0.10, 0.20, rr)) * 0.9);
    let ring_a = (1.0 - smoothstep(0.03, 0.07, abs(rr - 0.60))) * 0.25;
    total = max(total, ring_a);
    let wf = smoothstep(0.0, 0.05, cyc) * (1.0 - smoothstep(0.95, 1.0, cyc));
    let tw = 0.88 + 0.12 * sin(t * 0.9 + h1 * 40.0);
    return total * wf * tw;
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = rune_param(0u);
    let uv = (in.uv * u_rune.pixel_size - u_rune.layer_offset)
        / max(u_rune.layer_size, vec2<f32>(1.0));
    let aspect = u_rune.layer_size.x / max(u_rune.layer_size.y, 1.0);
    let pa = vec2<f32>(uv.x * aspect, uv.y);

    let far_col = vec3<f32>(0.88, 0.93, 1.0);
    let mid_col = vec3<f32>(0.93, 0.97, 1.0);
    let near_col = vec3<f32>(0.97, 0.99, 1.0);
    let bokeh_col = vec3<f32>(0.78, 0.87, 1.0);
    let crystal_col = vec3<f32>(0.95, 0.98, 1.0);

    var acc = 0.0;
    var sumw = 0.0;
    var colsum = vec3<f32>(0.0, 0.0, 0.0);

    var wgt = 0.0;
    wgt = flake_alpha(pa, t, 34.0, 0.045, 3.1, 0.0, 0.006, 0.45, 0.95, 0.006) * 0.70;
    colsum += far_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);
    wgt = flake_alpha(pa, t, 34.0, 0.045, 3.1, 1.0, 0.006, 0.45, 0.95, 0.006) * 0.70;
    colsum += far_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);
    wgt = flake_alpha(pa, t, 34.0, 0.045, 3.1, 2.0, 0.006, 0.45, 0.95, 0.006) * 0.70;
    colsum += far_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);

    wgt = flake_alpha(pa, t, 22.0, 0.065, 7.7, 0.0, 0.009, 0.55, 0.95, 0.010) * 0.85;
    colsum += mid_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);
    wgt = flake_alpha(pa, t, 22.0, 0.065, 7.7, 1.0, 0.009, 0.55, 0.95, 0.010) * 0.85;
    colsum += mid_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);
    wgt = flake_alpha(pa, t, 22.0, 0.065, 7.7, 2.0, 0.009, 0.55, 0.95, 0.010) * 0.85;
    colsum += mid_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);

    wgt = flake_alpha(pa, t, 13.0, 0.090, 13.9, 0.0, 0.015, 0.65, 0.92, 0.016) * 0.95;
    colsum += near_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);
    wgt = flake_alpha(pa, t, 13.0, 0.090, 13.9, 1.0, 0.015, 0.65, 0.92, 0.016) * 0.95;
    colsum += near_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);
    wgt = flake_alpha(pa, t, 13.0, 0.090, 13.9, 2.0, 0.015, 0.65, 0.92, 0.016) * 0.95;
    colsum += near_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);

    wgt = flake_alpha(pa, t, 7.0, 0.030, 23.3, 0.0, 0.050, 0.92, 0.85, 0.008) * 0.14;
    colsum += bokeh_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);
    wgt = flake_alpha(pa, t, 7.0, 0.030, 23.3, 1.0, 0.050, 0.92, 0.85, 0.008) * 0.14;
    colsum += bokeh_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);

    wgt = crystal_alpha(pa, t) * 0.95;
    colsum += crystal_col * wgt;
    sumw += wgt;
    acc += wgt * (1.0 - acc);

    let fade = smoothstep(0.0, 0.9, t) * (1.0 - smoothstep(5.0, 6.0, t));
    let alpha = clamp(acc, 0.0, 1.0) * fade;
    if alpha <= 0.0 || sumw <= 0.0 {
        return rune_from_srgb(vec4<f32>(0.0, 0.0, 0.0, 0.0));
    }
    let rgb = colsum / sumw;
    return rune_from_srgb(vec4<f32>(rgb, alpha));
}
