//! Standalone celebration preview: a plain Rune window with no desktop
//! services, plugins, or config. `SIGIL_SHOWCASE=1` runs it (see main);
//! keys 1-8 (re)start an effect and Escape quits.
//!
//! Headless fixture scenes (`--scene confetti|fireworks|snow|spell|fire|blood|wasted|rage`)
//! pin the effect at its representative moment for `--snap` captures;
//! `SIGIL_TIME` (seconds) overrides that fixed moment in fixture scenes only.
//! `--scene demo` instead plays a scripted reel over a static desktop
//! backdrop (no legend, no controls): 0.5s pause, then confetti, fireworks,
//! snow, spell, and fire at their own durations with 0.5s gaps, then a
//! 0.5s end pause. Its timing comes from `Tx::clock` in poll, so headless
//! `--at`/`--video` virtual time steps the same reel. `--scene blood-demo`,
//! `--scene wasted-demo` and `--scene rage-demo` play one effect over the
//! backdrop for 12s, 6s and 15s respectively, without pauses or gaps.
use crate::{
    celebration::{self, Kind, TICK_DT},
    theme::ThemeId,
};

/// The standalone showcase is independent of user config: always Classic.
fn classic() -> crate::theme::Theme {
    *ThemeId::Classic.theme()
}
use rune::{
    App, AppSpec, Color, Cx, El, ElementShader, ImageCache, Key, KeyEvent, SurfaceFit, TextStyle,
    Tx, WakeKey, col, el, row, text,
};
use std::{cell::Cell, sync::Arc};

const TICK: WakeKey = WakeKey::new(1);
const SIZE: (f32, f32) = (960., 640.);

struct Showcase {
    kind: Kind,
    started: Option<f64>,
    elapsed: f32,
    /// Fixed elapsed seconds in a fixture scene; `None` while playing live.
    fixed: Option<f32>,
    reduced: Cell<bool>,
    /// Scripted playback over the simulated desktop.
    demo: bool,
    /// A single effect without pauses, or `None` for the original reel.
    single_demo: Option<Kind>,
    demo_started: Option<f64>,
    demo_frame: Option<(Kind, f32)>,
    icons: ImageCache,
}

impl Default for Showcase {
    fn default() -> Self {
        Self {
            kind: Kind::Confetti,
            started: None,
            elapsed: 0.,
            fixed: None,
            reduced: Cell::new(false),
            demo: false,
            single_demo: None,
            demo_started: None,
            demo_frame: None,
            icons: ImageCache::new(Arc::new(|| {})),
        }
    }
}

impl Showcase {
    fn start(&mut self, kind: Kind, tx: &Tx) {
        self.demo = false;
        self.single_demo = None;
        self.kind = kind;
        self.fixed = None;
        self.started = Some(tx.clock());
        self.elapsed = 0.;
    }

    fn show_fixed(&mut self, kind: Kind) {
        self.demo = false;
        self.single_demo = None;
        self.kind = kind;
        self.elapsed = fixture_time(kind);
        self.fixed = Some(self.elapsed);
    }

    /// Enter the scripted reel; poll anchors its start at the first tick.
    fn show_demo(&mut self, single: Option<Kind>) {
        self.demo = true;
        self.single_demo = single;
        self.fixed = None;
        self.started = None;
        self.demo_started = None;
        self.demo_frame = None;
        self.elapsed = 0.;
    }

    fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        if self.fixed.is_some() {
            return false;
        }
        if self.demo {
            // Reel time from the transaction clock, so headless virtual
            // time (--at/--video) steps the same sequence as live. The
            // first poll anchors t=0; pauses show the backdrop alone and
            // polling stops once the end pause has played out.
            let now = tx.clock();
            let started = *self.demo_started.get_or_insert(now);
            let t = (now - started).max(0.);
            if t >= self.single_demo.map_or(DEMO_TOTAL, Kind::duration) {
                return self.demo_frame.take().is_some();
            }
            self.demo_frame = match self.single_demo {
                Some(kind) => Some((kind, t as f32)),
                None => demo_frame(t),
            };
            tx.wake_at_key(TICK, now + TICK_DT);
            return true;
        }
        if self.reduced.get() {
            return false;
        }
        let now = tx.clock();
        let started = self.started.get_or_insert(now);
        let duration = self.kind.duration();
        let laps = ((now - *started).max(0.) / duration).floor();
        if laps > 0. {
            *started += laps * duration;
        }
        self.elapsed = (now - *started).clamp(0., duration) as f32;
        tx.wake_at_key(TICK, now + TICK_DT);
        true
    }

    fn key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let digit = match &ev.key {
            // Cmd/Ctrl/Alt+digit belongs to the OS or window manager, not the preview.
            Key::Text(t) if !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt) => t
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .filter(|i| *i < Kind::ALL.len()),
            _ => None,
        };
        match (&ev.key, digit) {
            (Key::Escape, _) => {
                if !tx.key_repeat() {
                    tx.quit();
                }
                true
            }
            (_, Some(index)) if !self.demo => {
                if !tx.key_repeat() {
                    self.start(Kind::ALL[index], tx);
                }
                true
            }
            _ => false,
        }
    }
}

/// The original five effects in the `demo` reel, in order.
const DEMO_KINDS: [Kind; 5] = [
    Kind::Confetti,
    Kind::Fireworks,
    Kind::Snow,
    Kind::Spell,
    Kind::Fire,
];
/// Demo reel pauses/gaps in seconds. Effects run at `Kind::duration`.
const DEMO_PAUSE: f64 = 0.5;
const DEMO_GAP: f64 = 0.5;
/// 0.5 initial pause + effects (4+5+6+3+8) + four 0.5 gaps + 0.5 end.
const DEMO_TOTAL: f64 = 29.;

/// The effect showing at reel time `t` and its elapsed seconds, or `None`
/// during the initial pause, a gap, or the end pause (backdrop alone).
fn demo_frame(t: f64) -> Option<(Kind, f32)> {
    let mut cursor = DEMO_PAUSE;
    for kind in DEMO_KINDS {
        let end = cursor + kind.duration();
        if (cursor..end).contains(&t) {
            return Some((kind, (t - cursor) as f32));
        }
        cursor = end + DEMO_GAP;
    }
    None
}

/// Seconds pinned by a fixture scene: `SIGIL_TIME` when it parses to a
/// finite, non-negative number, otherwise the effect's representative moment.
fn fixture_time(kind: Kind) -> f32 {
    std::env::var("SIGIL_TIME")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.)
        .map_or_else(|| kind.representative(), |v| v as f32)
}

fn legend(current: Kind) -> El {
    let mut bar = row()
        .gap(8.)
        .center_y()
        .px(10.)
        .py(5.)
        .radius(8.)
        .fill(Color::BLACK.alpha(0.40));
    for (i, kind) in Kind::ALL.iter().enumerate() {
        let color = if *kind == current {
            classic().colors.text_strong
        } else {
            classic().colors.text_muted
        };
        bar = bar.child(
            text(format!("{} {}", i + 1, kind.title()))
                .font(TextStyle::new(12., 400.))
                .color(Color::srgb(color)),
        );
    }
    bar.child(
        text("Esc quit")
            .font(TextStyle::new(12., 400.))
            .color(Color::srgb(classic().colors.text_muted)),
    )
    .pin(Some(16.), Some(12.), None, None)
}

// Only the fixture image moves. The title and overlay stay in screen space.
const WASTED_DESKTOP: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let t = rune_param(0u);
    let strength = 1.0 - smoothstep(5.0, 6.0, t);
    let opening = 1.0 - smoothstep(0.0, 0.36, t);
    let impact = smoothstep(1.02, 1.05, t) * (1.0 - smoothstep(1.05, 1.30, t));
    let shake = vec2<f32>(sin(91.0 * t), cos(73.0 * t)) * (0.011 * opening + 0.007 * impact);
    let zoom = 1.0 + 0.12 * smoothstep(0.0, 5.0, t) * strength;
    let center = vec2<f32>(0.5);
    let uv = center + (in.uv - center) / zoom + shake;
    let inset = center / max(u_rune.pixel_size, vec2<f32>(1.0));
    let color = rune_to_srgb(rune_sample(clamp(uv, inset, vec2<f32>(1.0) - inset)));
    let gray = dot(color.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let fade = smoothstep(0.3, 1.0, t) * strength;
    return rune_from_srgb(vec4<f32>(mix(color.rgb, vec3<f32>(gray), fade), color.a));
}
"#;

fn desktop(s: &Showcase) -> El {
    // Set SIGIL_DEMO_BACKGROUND to a fixture PNG to render over a simulated desktop.
    let Some(path) = std::env::var_os("SIGIL_DEMO_BACKGROUND") else {
        return el().w_full().h_full();
    };
    let image = s.icons.file(std::path::Path::new(&path), SIZE.0, 2.);
    // Block on the decode so the first captured frame already shows the
    // backdrop; a missing/undecodable file leaves the window fill behind.
    let _ = image.wait();
    if image.error().is_some() {
        return el().w_full().h_full();
    }
    let backdrop = el()
        .w_full()
        .h_full()
        .pixels_fit(image.pixels(), SurfaceFit::Fill);
    if let Some((Kind::Wasted, elapsed)) = s.demo_frame {
        return el()
            .w_full()
            .h_full()
            .child(backdrop)
            .shader(ElementShader::new(WASTED_DESKTOP).uniform_f32(elapsed));
    }
    backdrop
}

fn demo_view(s: &Showcase) -> El {
    let mut frame = col()
        .w_full()
        .h_full()
        .fill(Color::srgb(classic().colors.window))
        .child(desktop(s));
    if let Some((kind, elapsed)) = s.demo_frame {
        frame = frame.child(
            el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .child(celebration::frame_kind(kind, elapsed)),
        );
    }
    frame
}

fn view(s: &Showcase, cx: &mut Cx<Showcase>) -> El {
    if s.demo {
        return demo_view(s);
    }
    let reduced = cx.is_reduced_motion();
    s.reduced.set(reduced);
    let elapsed = if let Some(fixed) = s.fixed {
        fixed
    } else if reduced {
        s.kind.representative()
    } else {
        s.elapsed
    };
    col()
        .w_full()
        .h_full()
        .fill(Color::srgb(classic().colors.window))
        .child(celebration::frame_kind(s.kind, elapsed))
        .child(legend(s.kind))
}

fn spec() -> AppSpec<Showcase> {
    AppSpec {
        poll: Some(Showcase::poll),
        on_key: Some(Showcase::key),
        scenes: &[
            ("confetti", |s| s.show_fixed(Kind::Confetti)),
            ("fireworks", |s| s.show_fixed(Kind::Fireworks)),
            ("snow", |s| s.show_fixed(Kind::Snow)),
            ("spell", |s| s.show_fixed(Kind::Spell)),
            ("fire", |s| s.show_fixed(Kind::Fire)),
            ("blood", |s| s.show_fixed(Kind::Blood)),
            ("wasted", |s| s.show_fixed(Kind::Wasted)),
            ("rage", |s| s.show_fixed(Kind::Rage)),
            ("demo", |s| s.show_demo(None)),
            ("blood-demo", |s| s.show_demo(Some(Kind::Blood))),
            ("wasted-demo", |s| s.show_demo(Some(Kind::Wasted))),
            ("rage-demo", |s| s.show_demo(Some(Kind::Rage))),
        ],
        ..AppSpec::new("Sigil Celebrations", SIZE, Showcase::default, view)
    }
}

pub fn run() {
    App::new(spec()).run();
}
