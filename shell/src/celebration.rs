//! Timed fullscreen celebration overlays: eight built-in effects shown on a
//! click-through, non-focus Rune overlay under the pointer (see toast.rs),
//! replaced in place when a new one starts.
//!
//! Each effect's shader reads elapsed seconds from rune_param(0u). The
//! overlay poll stamps that from the same logical clock Tx::clock reports
//! (start stored in show, elapsed recomputed per poll tick), so the shader
//! never depends on u_rune.time. Under reduced motion the view renders one
//! static representative frame and poll stops ticking.
use crate::Shell;
use rune::{
    App, Availability, Cx, DisplayTarget, El, ElementShader, KeyPolicy, OverlayHandle,
    OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, Tx, WakeKey, el,
};
use sigil_core::{Command, CommandRef, Icon};
use std::cell::Cell;

const EXPIRY: WakeKey = WakeKey::new(1);
const TICK: WakeKey = WakeKey::new(2);
/// Poll cadence while an effect animates; the expiry wake always fires alone.
pub(crate) const TICK_DT: f64 = 1.0 / 60.0;

/// The eight built-in celebrations. Ids are the manifest command ids, the
/// frame lookup keys, and the shader file stems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Confetti,
    Fireworks,
    Snow,
    Spell,
    Fire,
    Blood,
    Wasted,
    Rage,
}

impl Kind {
    pub(crate) const ALL: [Kind; 8] = [
        Kind::Confetti,
        Kind::Fireworks,
        Kind::Snow,
        Kind::Spell,
        Kind::Fire,
        Kind::Blood,
        Kind::Wasted,
        Kind::Rage,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Kind::Confetti => "confetti",
            Kind::Fireworks => "fireworks",
            Kind::Snow => "snow",
            Kind::Spell => "spell",
            Kind::Fire => "fire",
            Kind::Blood => "blood",
            Kind::Wasted => "wasted",
            Kind::Rage => "rage",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Kind::Confetti => "Confetti",
            Kind::Fireworks => "Fireworks",
            Kind::Snow => "Let It Snow",
            Kind::Spell => "Cast a Spell",
            Kind::Fire => "This Is Fine",
            Kind::Blood => "Blood Rain",
            Kind::Wasted => "Wasted",
            Kind::Rage => "Corporate Rage",
        }
    }

    /// Seconds the effect stays up before its overlay hides itself.
    pub(crate) fn duration(self) -> f64 {
        match self {
            Kind::Confetti => 4.,
            Kind::Fireworks => 5.,
            Kind::Snow => 6.,
            Kind::Spell => 3.,
            Kind::Fire => 8.,
            Kind::Blood => 12.,
            Kind::Wasted => 6.,
            Kind::Rage => 15.,
        }
    }

    /// The single frame shown under reduced motion: a representative moment
    /// partway through the effect rather than its first instant.
    pub(crate) fn representative(self) -> f32 {
        match self {
            Kind::Confetti => 1.2,
            Kind::Fireworks => 1.5,
            Kind::Snow => 3.,
            Kind::Spell => 1.,
            Kind::Fire => 2.5,
            Kind::Blood => 6.,
            Kind::Wasted => 2.5,
            Kind::Rage => 9.68,
        }
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Kind::Confetti => &["celebration", "party", "confetti"],
            Kind::Fireworks => &["celebration", "party", "fireworks"],
            Kind::Snow => &["celebration", "snow", "winter", "holiday"],
            Kind::Spell => &["celebration", "magic", "sparkle", "spell"],
            Kind::Fire => &["celebration", "fire", "fine"],
            Kind::Blood => &["celebration", "blood", "rain"],
            Kind::Wasted => &["celebration", "wasted"],
            Kind::Rage => &["celebration", "corporate", "rage", "printer", "stapler"],
        }
    }

    /// Manifest command for this effect on the shell's own plugin. No default
    /// hotkey: assign one under [hotkeys] "sigil.<id>" or in Settings; the
    /// registered shortcut then bypasses the panel (see Shell::show_command).
    pub(crate) fn spec(self) -> Command {
        let mut command = Command::view(self.id(), self.title()).icon(Icon::Symbol("emoji"));
        for keyword in self.keywords() {
            command = command.keyword(keyword);
        }
        command
    }

    pub(crate) fn from_command(command: &CommandRef) -> Option<Self> {
        (command.plugin == crate::streamer::ID)
            .then(|| {
                Kind::ALL
                    .into_iter()
                    .find(|kind| kind.id() == command.command.0)
            })
            .flatten()
    }
}

/// WGSL source for one effect kind. Each shader reads elapsed seconds
/// from rune_param(0u); see the overlay poll for the time base.
fn source(kind: Kind) -> &'static str {
    match kind {
        Kind::Confetti => include_str!("celebration/confetti.wgsl"),
        Kind::Fireworks => include_str!("celebration/fireworks.wgsl"),
        Kind::Snow => include_str!("celebration/snow.wgsl"),
        Kind::Spell => include_str!("celebration/spell.wgsl"),
        Kind::Fire => include_str!("celebration/fire.wgsl"),
        Kind::Blood => include_str!("celebration/blood.wgsl"),
        Kind::Wasted => include_str!("celebration/wasted.wgsl"),
        Kind::Rage => concat!(
            include_str!("celebration/rage_printer.wgsl"),
            "\n",
            include_str!("celebration/rage_paper.wgsl"),
            "\n",
            include_str!("celebration/rage_stapler.wgsl"),
            "\n",
            include_str!("celebration/rage_debris.wgsl"),
            "\n",
            include_str!("celebration/rage.wgsl"),
        ),
    }
}

pub(crate) fn frame_kind(kind: Kind, elapsed: f32) -> El {
    el().w_full()
        .h_full()
        .shader(ElementShader::new(source(kind)).uniform_f32(elapsed.max(0.)))
}

/// Live overlay state. Starting a new effect replaces the current one and
/// restarts its clock; showing the panel does not dismiss it.
#[derive(Default)]
pub(crate) struct Celebration {
    kind: Option<Kind>,
    started: f64,
    deadline: f64,
    elapsed: f32,
    reduced: Cell<bool>,
    handle: Option<OverlayHandle<Self>>,
}

impl Celebration {
    /// Register once, fullscreen on the display under the pointer, taking no
    /// keys and no pointer input. OverlayPlacement::FullScreen overrides the
    /// nominal size with the whole display, taskbar areas included.
    pub fn install(app: &mut App<Shell>) -> OverlayHandle<Self> {
        let options = OverlayOptions {
            display: DisplayTarget::UnderPointer,
            keys: KeyPolicy::None,
            input: OverlayInput::None,
            placement: Some(OverlayPlacement::FullScreen),
            ..Default::default()
        };
        app.overlay(
            OverlaySpec::new("sigil-celebration", (1., 1.), Self::view)
                .options(options)
                .poll(Self::poll),
            Self::default(),
        )
    }

    fn view(&self, cx: &mut Cx<Self>) -> El {
        let Some(kind) = self.kind else {
            return el().w_full().h_full();
        };
        let reduced = cx.is_reduced_motion();
        self.reduced.set(reduced);
        frame_kind(
            kind,
            if reduced {
                kind.representative()
            } else {
                self.elapsed
            },
        )
    }

    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(kind) = self.kind else {
            return false;
        };
        if self.handle.is_none() {
            return false;
        }
        if now >= self.deadline {
            if let Some(handle) = self.handle.take() {
                handle.hide();
            }
            tx.cancel_wake(EXPIRY);
            tx.cancel_wake(TICK);
            self.kind = None;
            self.elapsed = 0.;
            return false;
        }
        self.elapsed = (now - self.started).clamp(0., kind.duration()) as f32;
        tx.wake_at_key(EXPIRY, self.deadline);
        if self.reduced.get() {
            return false;
        }
        tx.wake_at_key(TICK, (now + TICK_DT).min(self.deadline));
        true
    }

    /// Replace any running celebration and restart its lifetime from the
    /// overlay transaction's clock.
    pub fn show(handle: &OverlayHandle<Self>, kind: Kind) {
        if handle.availability() == Availability::Unavailable {
            return;
        }
        let control = handle.clone();
        handle.update(move |s, tx| s.begin(kind, control, tx));
        handle.show();
    }

    // (Re)start from the transaction clock: the body of show's overlay update.
    fn begin(&mut self, kind: Kind, control: OverlayHandle<Self>, tx: &mut Tx) {
        self.kind = Some(kind);
        self.started = tx.clock();
        self.deadline = self.started + kind.duration();
        self.elapsed = 0.;
        self.reduced.set(false);
        tx.wake_at_key(EXPIRY, self.deadline);
        tx.wake_at_key(TICK, (self.started + TICK_DT).min(self.deadline));
        self.handle = Some(control);
    }
}

#[cfg(test)]
mod props;

impl Shell {
    /// Start (or replace) a celebration on the overlay and hide the launcher.
    pub(crate) fn celebrate(&mut self, kind: Kind, tx: &mut Tx) {
        self.begin_action();
        if self.visible {
            self.dismiss(tx);
        }
        if let Some(handle) = &self.celebration {
            Celebration::show(handle, kind);
        }
    }

    /// Run the celebration named by a sigil command ref, if it is one.
    pub(crate) fn celebrate_command(&mut self, command: &CommandRef, tx: &mut Tx) -> bool {
        let Some(kind) = Kind::from_command(command) else {
            return false;
        };
        self.celebrate(kind, tx);
        true
    }
}
