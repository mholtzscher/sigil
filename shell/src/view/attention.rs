//! Attention rendering for marked list rows: a feathered diagonal sweep behind
//! the row content, plus a compact label badge beside the accessories.
//!
//! The sweep is a clocked element shader: Rune's shared runtime clock drives
//! the band left to right over a 2 s cycle (phase offset so the band is
//! centred at t=0), moving in lockstep on every row that paints it. Rune only
//! counts the clock for clip-visible shader layers, so rows that are culled
//! never keep the window animating. Reduced motion (or a hidden panel) gets a
//! static tint at the same 10% peak alpha instead.

use crate::theme::Theme;
use rune::{Color, El, ElementShader, el, row, text, tok::type_};
use sigil_core::Attention;

/// Peak alpha of the sweep and of the static tint.
const PEAK_ALPHA: f32 = 0.10;
/// Badge fill alpha; badge text and sweep use the full theme colour.
const BADGE_ALPHA: f32 = 0.15;

/// Feathered diagonal band sweeping left to right every 2 s. The tint arrives
/// as a `uniform_color` (linear RGBA in params 0..=3), so param 3 is the peak
/// alpha. The band's support is exactly `centre ± 0.28`, so it fully leaves
/// the row at both ends of the cycle instead of clamping at the edge.
const SWEEP_WGSL: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let tint = rune_linear_to_srgb(vec3<f32>(rune_param(0u), rune_param(1u), rune_param(2u)));
    let peak = rune_param(3u);
    let center = -0.30 + 1.60 * fract(u_rune.time / 2.0 + 0.5);
    let local_px = in.uv * u_rune.pixel_size - u_rune.layer_offset;
    let uv01 = local_px / max(u_rune.layer_size, vec2<f32>(1.0));
    let axis = normalize(vec2<f32>(1.0, 0.18));
    let rel_px = (uv01 - vec2<f32>(0.5)) * u_rune.layer_size;
    let extent = abs(axis.x) * u_rune.layer_size.x + abs(axis.y) * u_rune.layer_size.y;
    let coord = 0.5 + dot(rel_px, axis) / max(extent, 1.0);
    let fall = 1.0 - smoothstep(0.0, 0.28, abs(coord - center));
    return rune_from_srgb(vec4<f32>(tint, peak * fall));
}
"#;

/// The theme colour for an attention level.
pub(super) fn color(theme: &Theme, attention: Attention) -> Color {
    Color::srgb(match attention {
        Attention::Important => theme.colors.attention_important,
        Attention::TimeSensitive => theme.colors.attention_time_sensitive,
        Attention::Critical => theme.colors.attention_critical,
    })
}

/// The compact badge label for an attention level.
pub(super) fn label(attention: Attention) -> &'static str {
    match attention {
        Attention::Important => "Important",
        Attention::TimeSensitive => "Time-sensitive",
        Attention::Critical => "Critical",
    }
}

/// Full-row attention wash, drawn as the row's first (rearmost) child and
/// clipped to the row's rounded corners. When `animate` is false (reduced
/// motion or hidden panel) it is a static tint at the sweep's peak alpha.
pub(super) fn overlay(theme: &Theme, attention: Attention, animate: bool) -> El {
    let tint = color(theme, attention);
    let radius = theme.row_radius;
    let clipped = |wash: El| {
        el().radius(radius)
            .clip_rounded(radius)
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .child(wash.w_full().h_full())
    };
    if animate {
        clipped(
            el().shader(
                ElementShader::new(SWEEP_WGSL)
                    .with_clock()
                    .uniform_color(tint.alpha(PEAK_ALPHA)),
            ),
        )
    } else {
        clipped(el().fill(tint.alpha(PEAK_ALPHA)))
    }
}

/// Compact label badge in the attention colour, shown alongside accessories.
/// On a selected row the strong selection fill can swallow the tint, so the
/// badge sits on an opaque window-coloured backing that keeps its text at
/// readable contrast over any theme's selection.
pub(super) fn badge(theme: &Theme, attention: Attention, selected: bool) -> El {
    let tint = color(theme, attention);
    let fill = if selected {
        Color::srgb(theme.colors.window)
    } else {
        tint.alpha(BADGE_ALPHA)
    };
    row()
        .px(7.)
        .radius((theme.key_radius - 1.).max(0.))
        .fill(fill)
        .child(
            text(label(attention))
                .font(type_::LABEL)
                .color(tint)
                .truncate_fade(),
        )
}

#[cfg(test)]
#[path = "attention_props.rs"]
mod props;
