//! A non-focus-stealing top-center reminder for an imminent meeting.
use crate::{Shell, calendar::Reminder, theme};
use rune::{
    Align, App, AppHandle, Availability, Color, Cx, DisplayTarget, El, KeyPolicy, LocalTime,
    OverlayHandle, OverlayInput, OverlayOptions, OverlaySpec, ScreenEdge, TxHandler, col, el, row,
    spacer, text, tok::type_,
};
use sigil_core::ItemKey;

fn subtitle(meeting: &Reminder) -> String {
    let t = LocalTime::at(meeting.start.saturating_mul(1000));
    let detail = match meeting.links.as_slice() {
        [(_, provider)] => provider.clone(),
        links => format!("{} join options", links.len()),
    };
    format!("Starts at {:02}:{:02} · {detail}", t.hour, t.minute)
}

fn button(key: String, label: String, primary: bool, busy: bool, handler: TxHandler) -> El {
    let (fill, foreground, hover) = match (primary, busy) {
        (true, false) => (theme::ACCENT, theme::ON_ACCENT, theme::ACCENT),
        (_, true) => (
            theme::POPOVER_SELECTION,
            theme::TEXT_MUTED,
            theme::POPOVER_SELECTION,
        ),
        (false, false) => (theme::POPOVER, 0xffffff, theme::POPOVER_SELECTION),
    };
    row()
        .key(key)
        .role("button")
        .label(label.clone())
        .hit()
        .preserve_focus_on_press(true)
        .h(34.)
        .px(12.)
        .center()
        .radius(9.)
        .fill(Color::srgb(fill))
        .hover(Color::srgb(hover))
        .border(1., Color::WHITE.alpha(0.17))
        .on_press(handler)
        .child(
            text(label)
                .font(type_::BODY)
                .color(Color::srgb(foreground))
                .truncate_fade(),
        )
}

/// None dismisses; Some(key) joins that destination.
pub(crate) fn card<F>(meeting: &Reminder, busy: bool, failed: bool, action: F) -> El
where
    F: Fn(Option<ItemKey>) -> TxHandler,
{
    let mut joins = row()
        .key("reminder-joins")
        .grow(1.)
        .min_w(0.)
        .gap(8.)
        .hit()
        .scroll_x()
        .scroll_x_wheel(true);
    let single = meeting.links.len() == 1;
    for (i, (destination, label)) in meeting.links.iter().enumerate() {
        let key = if single {
            "reminder-join".into()
        } else {
            format!("reminder-join-{i}")
        };
        let join_label = match (single, busy) {
            (true, true) => "Opening\u{2026}".into(),
            (true, false) => "Join meeting".into(),
            (false, _) => label.clone(),
        };
        let click = action(Some(destination.clone()));
        let join = button(key, join_label, single, busy, click);
        joins = joins.child(if single {
            join.grow(1.)
        } else {
            join.w(if meeting.links.len() == 3 { 101. } else { 148. })
                .shrink_by(0.)
        });
    }
    let mut card = col()
        .key("reminder-card")
        .w_full()
        .h_full()
        .padding(12.)
        .gap(6.)
        .radius(14.)
        .fill(Color::srgb(theme::SURFACE))
        .border(1., Color::srgb(theme::ACCENT).alpha(0.55))
        .child(
            text(meeting.title.clone())
                .key("reminder-title")
                .font(type_::TITLE.lh(24.))
                .color(Color::WHITE)
                .truncate_fade(),
        )
        .child(
            text(subtitle(meeting))
                .key("reminder-subtitle")
                .font(type_::LABEL)
                .color(Color::srgb(theme::TEXT_MUTED))
                .truncate_fade(),
        );
    if failed {
        card = card.child(
            text("Couldn't open meeting")
                .key("reminder-failed")
                .font(type_::LABEL)
                .color(Color::srgb(theme::ERROR)),
        );
    }
    card.child(spacer()).child(
        row()
            .key("reminder-actions")
            .w_full()
            .h(34.)
            .gap(8.)
            .center_y()
            .child(button(
                "reminder-dismiss".into(),
                "Dismiss".into(),
                false,
                busy,
                action(None),
            ))
            .child(joins),
    )
}

/// Overlay state for the one meeting currently being offered.
pub(crate) struct Popup {
    offer: Option<(Reminder, bool, bool)>,
    shell: AppHandle<Shell>,
}

impl Popup {
    pub fn install(app: &mut App<Shell>, shell: AppHandle<Shell>) -> OverlayHandle<Popup> {
        app.overlay(
            OverlaySpec::new("sigil-reminder", (430., 144.), Self::view)
                .edge(ScreenEdge::Top)
                .align(Align::Center)
                .margin(16.)
                .options(OverlayOptions {
                    display: DisplayTarget::UnderPointer,
                    keys: KeyPolicy::None,
                    input: OverlayInput::Regions,
                    ..Default::default()
                }),
            Popup { offer: None, shell },
        )
    }

    fn view(&self, _: &mut Cx<Self>) -> El {
        let Some((meeting, busy, failed)) = &self.offer else {
            return el().w_full().h_full();
        };
        card(meeting, *busy, *failed, |choice| {
            let shell = self.shell.clone();
            let key = meeting.key.clone();
            TxHandler::any(move |_tx| {
                let key = key.clone();
                let choice = choice.clone();
                shell.update(move |s, tx| s.reminder_action(key, choice, tx));
            })
        })
    }

    pub fn show(handle: &OverlayHandle<Popup>, meeting: Reminder, busy: bool, failed: bool) {
        if handle.availability() == Availability::Unavailable {
            return;
        }
        handle.update(move |s, _| s.offer = Some((meeting, busy, failed)));
        handle.show();
    }

    pub fn hide(handle: &OverlayHandle<Popup>) {
        handle.hide();
        handle.update(|s, _| s.offer = None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::Calendar;

    #[tear_pbt::test]
    fn subtitle_is_starts_at_local_start_with_link_detail() {
        use tear_pbt::prelude::*;
        property(
            (gens::i64_range(1..=600), gens::bool()),
            |_, (offset, multi)| {
                let start = crate::calendar::now() + offset;
                let links = if multi {
                    "https://meet.google.com/abc-defg-hij https://zoom.us/j/123456789"
                } else {
                    "https://meet.google.com/abc-defg-hij"
                };
                let calendar =
                    Calendar::fixture(vec![crate::fixture::event("Design review", start, links)]);
                let local = LocalTime::at(start * 1000);
                let detail = if multi {
                    "2 join options"
                } else {
                    "Google Meet"
                };
                assert_eq!(
                    subtitle(&calendar.reminders()[0]),
                    format!("Starts at {:02}:{:02} · {detail}", local.hour, local.minute)
                );
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }

    #[test]
    fn reminder_scenes_render_their_cards() {
        let render = |name: &str| {
            let spec = crate::spec();
            let scene = spec.scenes.iter().find(|(n, _)| *n == name).unwrap().1;
            let mut rt = App::new(spec).headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
            scene(&mut rt.state);
            rt.frame(0.);
            let tree = format!("{:?}", rt.accessibility_json());
            assert!(
                tree.contains("Starts at") && tree.contains("Dismiss"),
                "{tree}"
            );
            tree
        };
        let single = render("calendar-reminder");
        assert!(single.contains("Design review") && single.contains("Google Meet"));
        assert!(single.contains("Join meeting") && !single.contains("Zoom"));
        let multi = render("calendar-reminder-multi");
        for label in ["Project kickoff", "2 join options", "Zoom 1", "Zoom 2"] {
            assert!(multi.contains(label), "{multi}");
        }
        assert!(!multi.contains("Join meeting"));
        let busy = render("calendar-reminder-busy");
        assert!(busy.contains("Opening…") && !busy.contains("Join meeting"));
        let failed = render("calendar-reminder-failed");
        assert!(failed.contains("Couldn't open meeting") && failed.contains("Join meeting"));
        assert!(!failed.contains("Opening"));
    }
}
