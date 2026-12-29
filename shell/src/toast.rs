//! A click-through, independently timed surface for background completions.
use crate::{
    Shell,
    theme::{Theme, ThemeId},
};
use rune::{
    Align, App, Availability, Color, Cx, DisplayTarget, El, KeyPolicy, OverlayHandle, OverlayInput,
    OverlayOptions, OverlaySpec, ScreenEdge, Tx, row, text, tok::type_,
};

const EXPIRY: rune::WakeKey = rune::WakeKey::new(1);

/// The themed toast body, shared with the fixture scene that renders it in the panel.
pub(crate) fn card(theme: &Theme, message: &str) -> El {
    let c = &theme.colors;
    row()
        .key("toast-card")
        .w_full()
        .h_full()
        .radius(theme.window_radius)
        .fill(Color::srgb(c.surface))
        .border(1., Color::srgb(c.border))
        .px(18.)
        .center()
        .child(
            text(message.to_owned())
                .font(type_::BODY)
                .color(Color::srgb(c.text_strong))
                .truncate_fade(),
        )
}

/// The overlay owns its dismissal timer independently of panel visibility.
#[derive(Default)]
pub(crate) struct Toast {
    pub(crate) theme: ThemeId,
    message: String,
    deadline: f64,
    handle: Option<OverlayHandle<Self>>,
}
impl Toast {
    /// Register once without activating a window or taking keyboard focus.
    pub fn install(app: &mut App<Shell>) -> OverlayHandle<Self> {
        let options = OverlayOptions {
            display: DisplayTarget::UnderPointer,
            keys: KeyPolicy::None,
            input: OverlayInput::None,
            ..Default::default()
        };
        app.overlay(
            OverlaySpec::new("sigil-toast", (390., 50.), Self::view)
                .edge(ScreenEdge::Bottom)
                .align(Align::Center)
                .margin(42.)
                .options(options)
                .poll(Self::poll),
            Self::default(),
        )
    }
    fn view(&self, _: &mut Cx<Self>) -> El {
        card(self.theme.theme(), &self.message)
    }
    fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        if self.handle.is_some()
            && tx.clock() >= self.deadline
            && let Some(handle) = self.handle.take()
        {
            handle.hide();
            self.message.clear();
        }
        false
    }
    /// Restyle in place: the message, deadline and wake stay untouched.
    pub(crate) fn set_theme(handle: &OverlayHandle<Self>, theme: ThemeId) {
        handle.update(move |s, _| s.theme = theme);
    }
    /// Reopening the panel cancels both the overlay and its runtime wake.
    /// The theme survives so the next toast uses the latest appearance.
    pub fn dismiss(handle: &OverlayHandle<Self>) {
        handle.hide();
        handle.update(|s, tx| {
            tx.cancel_wake(EXPIRY);
            let theme = s.theme;
            *s = Self {
                theme,
                ..Default::default()
            };
        });
    }
    /// Replace any pending toast and restart its lifetime.
    pub fn show(handle: &OverlayHandle<Self>, message: String) {
        if handle.availability() == Availability::Unavailable {
            return;
        }
        let control = handle.clone();
        handle.update(move |s, tx| {
            s.message = message;
            s.deadline = tx.clock() + 1.5;
            tx.wake_at_key(EXPIRY, s.deadline);
            s.handle = Some(control);
        });
        handle.show();
    }
}
