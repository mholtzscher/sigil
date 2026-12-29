//! A non-focus-stealing reminder for an imminent meeting, centered
//! horizontally at one third of the display height under the pointer.
use crate::{
    Shell,
    calendar::Reminder,
    theme::{Theme, ThemeId},
};
use rune::{
    Align, App, AppHandle, Availability, Color, Cx, DisplayTarget, El, KeyPolicy, LocalTime,
    OverlayHandle, OverlayInput, OverlayOptions, OverlaySpec, ScreenEdge, TxHandler, col, el, row,
    spacer, text, tok::type_,
};
use sigil_core::ItemKey;

/// Reminder size in points, shared by production placement and fixture scenes.
pub(crate) const SIZE: (f32, f32) = (430., 144.);
const DEFAULT_MARGIN: f32 = 16.;

/// Top margin that centers the reminder vertically at one third of a screen
/// `screen_height` points tall, clamped so the margin is never negative.
pub(crate) fn top_margin(screen_height: f32) -> f32 {
    (screen_height / 3. - SIZE.1 / 2.).max(0.)
}

/// Index of the display whose half-open bounds `[x, x + w) x [y, y + h)`
/// contain `point` (top-down), so a shared edge belongs to the display below
/// or right of it.
#[cfg(any(target_os = "macos", test))]
fn display_index_at(bounds: &[[f64; 4]], point: (f64, f64)) -> Option<usize> {
    bounds.iter().position(|[x, y, w, h]| {
        point.0 >= *x && point.0 < x + w && point.1 >= *y && point.1 < y + h
    })
}

/// Display target and top margin from one pointer sample, resetting to the
/// defaults when no display contains the pointer.
#[cfg(target_os = "macos")]
fn pointer_placement() -> (DisplayTarget, f32) {
    let fallback = (DisplayTarget::UnderPointer, DEFAULT_MARGIN);
    if !rune_objc::foundation::NSThread::is_main_thread() {
        return fallback;
    }
    let displays = rune::displays();
    let bounds: Vec<[f64; 4]> = displays.iter().map(|d| d.native_bounds()).collect();
    let mouse = rune_objc::app_kit::NSEvent::mouse_location();
    let primary = displays.iter().position(|d| d.primary).unwrap_or(0);
    let Some(primary_height) = bounds.get(primary).map(|b| b[3]) else {
        return fallback;
    };
    let point = (mouse.x, primary_height - mouse.y);
    let Some(index) = display_index_at(&bounds, point) else {
        return fallback;
    };
    let Some(id) = displays.get(index).and_then(|d| d.id.clone()) else {
        return fallback;
    };
    (DisplayTarget::Id(id), top_margin(bounds[index][3] as f32))
}

fn subtitle(meeting: &Reminder) -> String {
    let t = LocalTime::at(meeting.start.saturating_mul(1000));
    let detail = match meeting.links.as_slice() {
        [(_, provider)] => provider.clone(),
        links => format!("{} join options", links.len()),
    };
    format!("Starts at {:02}:{:02} · {detail}", t.hour, t.minute)
}

fn button(
    theme: &Theme,
    key: String,
    label: String,
    primary: bool,
    busy: bool,
    handler: TxHandler,
) -> El {
    let c = &theme.colors;
    let (fill, foreground, hover) = match (primary, busy) {
        (true, false) => (c.accent, c.on_accent, c.accent),
        (_, true) => (c.popover_selection, c.selected_muted, c.popover_selection),
        // Hover changes only the fill, so use the selection colour paired with text_strong.
        (false, false) => (c.popover, c.text_strong, c.text_selection),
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
        .border(1., Color::srgb(c.border))
        .on_press(handler)
        .child(
            text(label)
                .font(type_::BODY)
                .color(Color::srgb(foreground))
                .truncate_fade(),
        )
}

/// None dismisses; Some(key) joins that destination.
pub(crate) fn card<F>(theme: &Theme, meeting: &Reminder, busy: bool, failed: bool, action: F) -> El
where
    F: Fn(Option<ItemKey>) -> TxHandler,
{
    let c = &theme.colors;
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
        let join = button(theme, key, join_label, single, busy, click);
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
        .fill(Color::srgb(c.surface))
        .border(1., Color::srgb(c.accent).alpha(0.55))
        .child(
            text(meeting.title.clone())
                .key("reminder-title")
                .font(type_::TITLE.lh(24.))
                .color(Color::srgb(c.text_strong))
                .truncate_fade(),
        )
        .child(
            text(subtitle(meeting))
                .key("reminder-subtitle")
                .font(type_::LABEL)
                .color(Color::srgb(c.text_muted))
                .truncate_fade(),
        );
    if failed {
        card = card.child(
            text("Couldn't open meeting")
                .key("reminder-failed")
                .font(type_::LABEL)
                .color(Color::srgb(c.error)),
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
                theme,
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
    pub(crate) theme: ThemeId,
    offer: Option<(Reminder, bool, bool)>,
    shell: AppHandle<Shell>,
}

impl Popup {
    pub fn install(app: &mut App<Shell>, shell: AppHandle<Shell>) -> OverlayHandle<Popup> {
        app.overlay(
            OverlaySpec::new("sigil-reminder", SIZE, Self::view)
                .edge(ScreenEdge::Top)
                .align(Align::Center)
                .margin(DEFAULT_MARGIN)
                .options(OverlayOptions {
                    display: DisplayTarget::UnderPointer,
                    keys: KeyPolicy::None,
                    input: OverlayInput::Regions,
                    ..Default::default()
                }),
            Popup {
                theme: ThemeId::default(),
                offer: None,
                shell,
            },
        )
    }

    fn view(&self, _: &mut Cx<Self>) -> El {
        let Some((meeting, busy, failed)) = &self.offer else {
            return el().w_full().h_full();
        };
        card(self.theme.theme(), meeting, *busy, *failed, |choice| {
            let shell = self.shell.clone();
            let key = meeting.key.clone();
            TxHandler::any(move |_tx| {
                let key = key.clone();
                let choice = choice.clone();
                shell.update(move |s, tx| s.reminder_action(key, choice, tx));
            })
        })
    }

    /// Restyle in place: the offer, deadlines and callbacks stay untouched.
    pub(crate) fn set_theme(handle: &OverlayHandle<Popup>, theme: ThemeId) {
        handle.update(move |s, _| s.theme = theme);
    }

    pub fn show(
        handle: &OverlayHandle<Popup>,
        meeting: Reminder,
        busy: bool,
        failed: bool,
        opening: bool,
    ) {
        if handle.availability() == Availability::Unavailable {
            return;
        }
        handle.update(move |s, _| s.offer = Some((meeting, busy, failed)));
        if opening {
            #[cfg(target_os = "macos")]
            {
                let (display, margin) = pointer_placement();
                handle.set_display(display);
                handle.place(ScreenEdge::Top, margin);
            }
            handle.show();
        }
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
    fn appearance_reminder_button_contrast() {
        use tear_pbt::prelude::*;
        property(gens::bool(), |_, primary| {
            for id in ThemeId::ALL {
                for busy in [false, true] {
                    let el = button(
                        id.theme(),
                        "action".into(),
                        "Join".into(),
                        primary,
                        busy,
                        TxHandler::any(|_| {}),
                    );
                    let text = el.children[0].text.as_ref().unwrap().color.luminance();
                    for (state, fill) in [("rest", el.vis.fill), ("hover", el.vis.hover())] {
                        let bg = fill.luminance();
                        let ratio = (text.max(bg) + 0.05) / (text.min(bg) + 0.05);
                        assert!(
                            ratio >= 4.5,
                            "{id:?} primary={primary} busy={busy} {state}: {ratio:.2}:1"
                        );
                    }
                }
            }
        })
        .example(false)
        .example(true)
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }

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

    #[tear_pbt::test]
    fn top_margin_centers_reminder_at_a_third_of_screen_height() {
        use tear_pbt::prelude::*;
        let heights = gens::one_of([
            gens::i64_range(100..=5000),
            gens::constant_from([100, 200, 215, 216, 217, 432]),
        ]);
        property(heights, |_, height| {
            let height = height as f32;
            let margin = top_margin(height);
            assert!(
                margin >= 0. && margin.is_finite(),
                "margin {margin} for height {height}"
            );
            let center = margin + SIZE.1 / 2.;
            if height >= SIZE.1 * 1.5 {
                // Unclamped: distance below the center is twice the distance above it.
                assert!(
                    ((height - center) - 2. * center).abs() < 0.01,
                    "center {center} for height {height}"
                );
            } else {
                assert_eq!(margin, 0., "clamped margin for height {height}");
            }
        })
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }

    #[tear_pbt::test]
    fn display_index_at_selects_by_half_open_bounds() {
        use tear_pbt::prelude::*;
        let heights = gens::tuple((gens::i64_range(100..=2000), gens::i64_range(100..=2000)));
        property(heights, |_, (upper, lower)| {
            let (upper, lower) = (upper as f64, lower as f64);
            // Stacked displays sharing the edge y == upper, of differing heights:
            // the upper spans y in [0, upper), the lower [upper, upper + lower).
            let bounds = [[0., 0., 1000., upper], [0., upper, 500., lower]];
            let cases = [
                ((0., 0.), Some(0)),
                ((999., upper - 1.), Some(0)),
                ((0., upper), Some(1)),
                ((499., upper + lower - 1.), Some(1)),
                ((500., upper), None),
                ((999., upper), None),
                ((0., upper + lower), None),
                ((-1., 0.), None),
            ];
            for (point, expected) in cases {
                assert_eq!(
                    display_index_at(&bounds, point),
                    expected,
                    "point {point:?} for heights ({upper}, {lower})"
                );
            }
        })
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
