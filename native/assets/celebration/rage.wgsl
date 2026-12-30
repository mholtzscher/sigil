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
