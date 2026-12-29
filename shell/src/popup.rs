//! A non-focus-stealing top-center reminder for an imminent meeting.
//!
use crate::{Shell, calendar::Reminder, theme};
use rune::{
    Align, App, AppHandle, Availability, Color, Cx, DisplayTarget, El, KeyPolicy, LocalTime,
    OverlayHandle, OverlayInput, OverlayOptions, OverlaySpec, ScreenEdge, TxHandler, col, el, row,
    spacer, text, tok::type_,
};
use sigil_core::ItemKey;

/// "Starts at 14:32 · Google Meet" for one link, "Starts at 14:32 · 2 join
/// options" for several: the meeting's local start only, so the label can
/// never go stale while the popup is up.
fn subtitle(meeting: &Reminder) -> String {
    let t = LocalTime::at(meeting.start.saturating_mul(1000));
    let detail = match meeting.links.len() {
        0 => String::new(),
        1 => format!(" \u{00b7} {}", meeting.links[0].1),
        n => format!(" \u{00b7} {n} join options"),
    };
    format!("Starts at {:02}:{:02}{detail}", t.hour, t.minute)
}

fn click_handler(
    shell: Option<AppHandle<Shell>>,
    key: ItemKey,
    choice: Option<ItemKey>,
) -> TxHandler {
    TxHandler::any(move |_tx| {
        if let Some(shell) = &shell {
            let key = key.clone();
            let choice = choice.clone();
            shell.update(move |s, tx| s.reminder_action(key, choice, tx));
        }
    })
}

fn button(key: String, label: String, primary: bool, busy: bool, handler: TxHandler) -> El {
    let (fill, foreground) = match (primary, busy) {
        (true, false) => (theme::ACCENT, theme::ON_ACCENT),
        (_, true) => (theme::POPOVER_SELECTION, theme::TEXT_MUTED),
        (false, false) => (theme::POPOVER, 0xffffff),
    };
    let mut button = row()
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
        .border(1., Color::WHITE.alpha(0.17))
        .on_press(handler)
        .child(
            text(label)
                .font(type_::BODY)
                .color(Color::srgb(foreground))
                .truncate_fade(),
        );
    if !primary && !busy {
        button = button.hover(Color::srgb(theme::POPOVER_SELECTION));
    }
    button
}

/// The reminder card, shared by the live overlay and the fixture scene in
/// the panel: title first, one muted subtitle line, then a single action
/// row (Dismiss, then Join or the provider buttons). `action` builds the
/// press handler for a click: `None` dismisses, `Some(destination)` joins
/// through that destination.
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
    if meeting.links.len() == 1 {
        let (destination, _) = &meeting.links[0];
        joins = joins.child(
            button(
                "reminder-join".into(),
                if busy {
                    "Opening\u{2026}".into()
                } else {
                    "Join meeting".into()
                },
                true,
                busy,
                action(Some(destination.clone())),
            )
            .grow(1.),
        );
    } else {
        for (i, (destination, label)) in meeting.links.iter().enumerate() {
            joins = joins.child(
                button(
                    format!("reminder-join-{i}"),
                    label.clone(),
                    false,
                    busy,
                    action(Some(destination.clone())),
                )
                .w(if meeting.links.len() == 3 { 101. } else { 148. })
                .shrink_by(0.),
            );
        }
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
#[derive(Default)]
pub(crate) struct Popup {
    meeting: Option<Reminder>,
    busy: bool,
    failed: bool,
    shell: Option<AppHandle<Shell>>,
}

impl Popup {
    /// Register once, top-center on the display under the pointer, without
    /// taking keyboard focus. Clicks land only on the card's buttons.
    pub fn install(app: &mut App<Shell>, shell: AppHandle<Shell>) -> OverlayHandle<Popup> {
        let options = OverlayOptions {
            display: DisplayTarget::UnderPointer,
            keys: KeyPolicy::None,
            input: OverlayInput::Regions,
            ..Default::default()
        };
        app.overlay(
            OverlaySpec::new("sigil-reminder", (430., 144.), Self::view)
                .edge(ScreenEdge::Top)
                .align(Align::Center)
                .margin(16.)
                .options(options),
            Popup {
                shell: Some(shell),
                ..Self::default()
            },
        )
    }

    fn view(&self, _: &mut Cx<Self>) -> El {
        let Some(meeting) = &self.meeting else {
            return el().w_full().h_full();
        };
        let shell = self.shell.clone();
        let key = meeting.key.clone();
        card(meeting, self.busy, self.failed, move |choice| {
            click_handler(shell.clone(), key.clone(), choice)
        })
    }

    /// Offer `meeting`, replacing any current offer.
    pub fn show(handle: &OverlayHandle<Popup>, meeting: Reminder, busy: bool, failed: bool) {
        if handle.availability() == Availability::Unavailable {
            return;
        }
        handle.update(move |s, _| {
            s.meeting = Some(meeting);
            s.busy = busy;
            s.failed = failed;
        });
        handle.show();
    }

    /// Withdraw the offer and clear its state.
    pub fn hide(handle: &OverlayHandle<Popup>) {
        handle.hide();
        handle.update(|s, _| {
            s.meeting = None;
            s.busy = false;
            s.failed = false;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::Calendar;
    use sigil_calendar::Event;

    #[tear_pbt::test]
    fn subtitle_is_starts_at_local_start_with_link_detail() {
        use tear_pbt::prelude::*;
        property(
            (gens::i64_range(1..=600), gens::bool()),
            |_, (offset, multi)| {
                let start = crate::calendar::now() + offset;
                let calendar = Calendar::fixture(vec![Event {
                    id: "fixture".into(),
                    title: "Design review".into(),
                    start,
                    end: start + 1800,
                    all_day: false,
                    cancelled: false,
                    declined: false,
                    url: Some("https://meet.google.com/abc-defg-hij".into()),
                    location: None,
                    notes: multi.then(|| "https://zoom.us/j/123456789".into()),
                }]);
                let label = subtitle(&calendar.reminders()[0]);
                let (time, detail) = label
                    .strip_prefix("Starts at ")
                    .unwrap()
                    .split_once(" · ")
                    .unwrap();
                assert_eq!(
                    detail,
                    if multi {
                        "2 join options"
                    } else {
                        "Google Meet"
                    }
                );
                let local = LocalTime::at(start * 1000);
                let (hour, minute) = time.split_once(':').unwrap();
                assert_eq!(hour.parse::<u32>().unwrap(), local.hour);
                assert_eq!(minute.parse::<u32>().unwrap(), local.minute);
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }

    #[test]
    fn fixture_card_renders_single_join_and_dismiss() {
        let mut rt =
            App::new(crate::spec()).headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
        crate::fixture::reminder(&mut rt.state, false);
        rt.frame(0.);
        let tree = format!("{:?}", rt.accessibility_json());
        assert!(tree.contains("Design review"), "title shown: {tree}");
        assert!(tree.contains("Starts at"), "subtitle shown: {tree}");
        assert!(tree.contains("Google Meet"), "provider shown: {tree}");
        assert!(tree.contains("Join meeting"), "single join shown: {tree}");
        assert!(tree.contains("Dismiss"), "dismiss shown: {tree}");
        assert!(
            !tree.contains("Zoom"),
            "no provider buttons for one link: {tree}"
        );
    }

    #[test]
    fn fixture_card_renders_numbered_provider_buttons() {
        let mut rt =
            App::new(crate::spec()).headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
        crate::fixture::reminder(&mut rt.state, true);
        rt.frame(0.);
        let tree = format!("{:?}", rt.accessibility_json());
        assert!(tree.contains("Project kickoff"), "title shown: {tree}");
        assert!(tree.contains("Starts at"), "subtitle shown: {tree}");
        assert!(
            tree.contains("2 join options"),
            "option count shown: {tree}"
        );
        assert!(tree.contains("Zoom 1"), "first provider shown: {tree}");
        assert!(tree.contains("Zoom 2"), "second provider shown: {tree}");
        assert!(tree.contains("Dismiss"), "dismiss shown: {tree}");
    }
}
