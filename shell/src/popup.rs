//! A non-focus-stealing reminder for an imminent meeting, centered
//! horizontally at one third of the display height under the pointer.
use crate::{
    Shell,
    calendar::Reminder,
    theme::{Theme, ThemeId},
};
use rune::{
    Align, App, AppHandle, Availability, Color, Cx, DisplayTarget, El, KeyPolicy, LocalTime,
    OverlayHandle, OverlayInput, OverlayOptions, OverlaySpec, ScreenEdge, TextStyle, TxHandler,
    col, el, row, spacer, text,
};
use sigil_calendar::{MeetingLink, Service};
use sigil_core::ItemKey;

/// Reminder size in points, shared by production placement and fixture scenes.
pub(crate) const SIZE: (f32, f32) = (424., 120.);
const DEFAULT_MARGIN: f32 = 16.;

static MEET_ICON: rune::Icon = rune::Icon::svg("meet", include_str!("../assets/meeting/meet.svg"));
static SLACK_ICON: rune::Icon =
    rune::Icon::svg("slack", include_str!("../assets/meeting/slack.svg"));
static TEAMS_ICON: rune::Icon =
    rune::Icon::svg("teams", include_str!("../assets/meeting/teams.svg"));
static ZOOM_ICON: rune::Icon = rune::Icon::svg("zoom", include_str!("../assets/meeting/zoom.svg"));
static CHEVRON_LEFT: rune::Icon = rune::Icon {
    name: "reminder-chevron-left",
    view: 24.,
    body: r#"<path d="M14.5 4.5 8 12l6.5 7.5" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static CHEVRON_RIGHT: rune::Icon = rune::Icon {
    name: "reminder-chevron-right",
    view: 24.,
    body: r#"<path d="M9.5 4.5 16 12l-6.5 7.5" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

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

/// Local `h:mm` on a 12-hour dial (midnight and noon both read 12) and AM/PM.
fn clock_parts(hour: u32, minute: u32) -> (String, &'static str) {
    let hour12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    (
        format!("{hour12}:{minute:02}"),
        if hour < 12 { "AM" } else { "PM" },
    )
}

fn start_clock(start: i64) -> (String, &'static str) {
    let t = LocalTime::at(start.saturating_mul(1000));
    clock_parts(t.hour, t.minute)
}

/// A card press: go to a page (target computed in the card) or choose a
/// destination (`None` dismisses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CardAction {
    Page(usize),
    Choose(Option<ItemKey>),
}

fn service_icon(service: Service) -> &'static rune::Icon {
    match service {
        Service::GoogleMeet => &MEET_ICON,
        Service::SlackHuddle => &SLACK_ICON,
        Service::Teams => &TEAMS_ICON,
        Service::Zoom => &ZOOM_ICON,
    }
}

fn short_label(link: &MeetingLink) -> String {
    let base = match link.service {
        Service::GoogleMeet => "Meet",
        Service::SlackHuddle => "Slack",
        Service::Teams => "Teams",
        Service::Zoom => "Zoom",
    };
    match link.ordinal {
        Some(ordinal) => format!("{base} {ordinal}"),
        None => base.to_string(),
    }
}

fn press(
    theme: &Theme,
    key: String,
    label: String,
    fill: Color,
    hover: Color,
    handler: TxHandler,
    disabled: bool,
) -> El {
    let button = row()
        .key(key)
        .role("button")
        .label(label)
        .hit()
        .preserve_focus_on_press(true)
        .center()
        .radius(theme.row_radius)
        .fill(fill)
        .hover(if disabled { fill } else { hover })
        .border(1., Color::srgb(theme.colors.border))
        .disabled(disabled);
    if disabled {
        button
    } else {
        button.on_press(handler)
    }
}

fn caption(text: &str, size: f32, weight: f32, color: Color) -> El {
    rune::text(text.to_string())
        .font(TextStyle::new(size, weight))
        .color(color)
        .truncate_fade()
}

fn pager_button(
    theme: &Theme,
    key: &'static str,
    label: &'static str,
    icon: &'static rune::Icon,
    enabled: bool,
    handler: TxHandler,
) -> El {
    let c = &theme.colors;
    // Enabled: on_selection on popover_selection. Disabled: text_muted on
    // popover. Both are contracted pairings in the theme catalogue tests.
    let (fill, foreground) = if enabled {
        (c.popover_selection, c.on_selection)
    } else {
        (c.popover, c.text_muted)
    };
    press(
        theme,
        key.to_string(),
        label.to_string(),
        Color::srgb(fill),
        Color::srgb(fill),
        handler,
        !enabled,
    )
    .w(24.)
    .h(54.)
    .child(rune::icon(icon, 16.).color(Color::srgb(foreground)))
}

pub(crate) fn card<F>(
    theme: &Theme,
    meeting: &Reminder,
    busy: bool,
    failed: bool,
    page: usize,
    action: F,
) -> El
where
    F: Fn(CardAction) -> TxHandler,
{
    let pages = meeting.links.chunks(3).count();
    let page = page.min(pages.saturating_sub(1));
    let visible = meeting.links.chunks(3).nth(page).unwrap_or(&[]);
    let (clock, ampm) = start_clock(meeting.start);
    let c = &theme.colors;
    let time_color = Color::srgb(c.accent_text);
    let accent = Color::srgb(c.accent);
    // Non-busy tiles/dismiss: text_strong on popover, also safe on the
    // text_selection hover. Busy: selected_muted on popover_selection.
    let hover = Color::srgb(c.text_selection);
    let soft = Color::srgb(if busy { c.popover_selection } else { c.popover });
    let foreground = Color::srgb(if busy {
        c.selected_muted
    } else {
        c.text_strong
    });

    let mut time = col()
        .key("reminder-time")
        .w(114.)
        .h_full()
        .pt(if failed && pages > 1 { 6. } else { 20. })
        .items_center()
        .gap(2.)
        .child(
            text(clock)
                .key("reminder-clock")
                .font(TextStyle::new(34., 550.).lh(40.).tracking(-1.))
                .color(time_color),
        )
        .child(
            text(ampm.to_string())
                .key("reminder-ampm")
                .font(TextStyle::new(13., 630.).lh(17.).tracking(1.))
                .color(time_color),
        );
    if pages > 1 {
        time = time.child(
            caption(
                &format!("{} / {}", page + 1, pages),
                13.,
                500.,
                Color::srgb(c.text_muted),
            )
            .key("reminder-page"),
        );
    }
    if failed {
        time = time
            .child(
                caption("Couldn't open", 11.5, 600., Color::srgb(c.error)).key("reminder-failed"),
            )
            .child(caption("meeting", 11.5, 600., Color::srgb(c.error)));
    }

    let header = row()
        .key("reminder-header")
        .w_full()
        .h(32.)
        .center_y()
        .gap(8.)
        .child(
            text(meeting.title.clone())
                .key("reminder-title")
                .grow(1.)
                .min_w(0.)
                .font(TextStyle::new(19., 600.).lh(24.))
                .color(Color::srgb(c.text_strong))
                .truncate_fade(),
        )
        .child(
            press(
                theme,
                "reminder-dismiss".into(),
                "Dismiss".into(),
                soft,
                hover,
                action(CardAction::Choose(None)),
                busy,
            )
            .w(80.)
            .h(32.)
            .child(caption("Dismiss", 13.5, 500., foreground)),
        );

    let links_row = match meeting.links.as_slice() {
        [link] => {
            let (visible, accessible, fill, text_color) = if busy {
                (
                    "Opening\u{2026}",
                    "Opening\u{2026}".to_string(),
                    soft,
                    foreground,
                )
            } else {
                (
                    "Join",
                    format!("Join {}", link.label()),
                    accent,
                    Color::srgb(c.on_accent),
                )
            };
            row()
                .key("reminder-single")
                .w_full()
                .h(49.)
                .mt(5.)
                .px(14.)
                .gap(12.)
                .center_y()
                .radius(theme.row_radius)
                .fill(Color::srgb(c.popover))
                .border(1., Color::srgb(c.border))
                .child(rune::icon(service_icon(link.service), 23.))
                .child(
                    caption(&link.label(), 14., 560., Color::srgb(c.text_strong))
                        .key("reminder-service")
                        .grow(1.)
                        .min_w(0.),
                )
                .child(
                    press(
                        theme,
                        "reminder-join".into(),
                        accessible,
                        fill,
                        if busy { soft } else { accent },
                        action(CardAction::Choose(Some(link.key.clone()))),
                        busy,
                    )
                    .w(90.)
                    .h(33.)
                    .child(caption(visible, 13.5, 600., text_color)),
                )
        }
        _ => {
            let paged = pages > 1;
            let mut links = row()
                .key("reminder-links")
                .w_full()
                .h(54.)
                .gap(if paged { 6. } else { 8. })
                .center_y();
            if paged {
                links = links.child(pager_button(
                    theme,
                    "reminder-prev-page",
                    "Previous links",
                    &CHEVRON_LEFT,
                    page > 0,
                    action(CardAction::Page(page.saturating_sub(1))),
                ));
            }
            let width = if paged {
                69.
            } else {
                let count = visible.len().max(1) as f32;
                (280. - (count - 1.) * 8.) / count
            };
            for (offset, link) in visible.iter().enumerate() {
                let tile = press(
                    theme,
                    format!("reminder-join-{}", page * 3 + offset),
                    link.label(),
                    soft,
                    hover,
                    action(CardAction::Choose(Some(link.key.clone()))),
                    busy,
                )
                .w(width)
                .h(54.)
                .child(
                    col()
                        .gap(5.)
                        .items_center()
                        .child(rune::icon(service_icon(link.service), 21.))
                        .child(caption(&short_label(link), 13., 500., foreground)),
                );
                links = links.child(tile);
            }
            if paged {
                if visible.len() < 3 {
                    links = links.child(spacer());
                }
                links = links.child(pager_button(
                    theme,
                    "reminder-next-page",
                    "Next links",
                    &CHEVRON_RIGHT,
                    page + 1 < pages,
                    action(CardAction::Page((page + 1).min(pages - 1))),
                ));
            }
            links
        }
    };

    row()
        .key("reminder-card")
        .w_full()
        .h_full()
        .radius(theme.window_radius)
        .fill(Color::srgb(c.surface))
        .border(1., Color::srgb(c.accent).alpha(0.55))
        .child(time)
        .child(
            col()
                .key("reminder-divider")
                .w(1.)
                .h_full()
                .pt(16.)
                .pb(16.)
                .child(el().w(1.).h_full().fill(Color::srgb(c.divider))),
        )
        .child(el().w(15.).h_full())
        .child(
            col()
                .key("reminder-content")
                .grow(1.)
                .min_w(0.)
                .h_full()
                .pt(14.)
                .pb(14.)
                .pr(14.)
                .gap(6.)
                .child(header)
                .child(links_row),
        )
}

struct Offer {
    meeting: Reminder,
    busy: bool,
    failed: bool,
    page: usize,
}

pub(crate) struct Popup {
    pub(crate) theme: ThemeId,
    offer: Option<Offer>,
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
        let Some(offer) = &self.offer else {
            return el().w_full().h_full();
        };
        let meeting_key = offer.meeting.key.clone();
        card(
            self.theme.theme(),
            &offer.meeting,
            offer.busy,
            offer.failed,
            offer.page,
            |action| match action {
                CardAction::Page(target) => TxHandler::new::<Popup>(move |s: &mut Popup, _tx| {
                    if let Some(offer) = &mut s.offer {
                        offer.page = target;
                    }
                }),
                CardAction::Choose(choice) => {
                    let shell = self.shell.clone();
                    let key = meeting_key.clone();
                    TxHandler::any(move |_tx| {
                        let key = key.clone();
                        let choice = choice.clone();
                        shell.update(move |s, tx| s.reminder_action(key, choice, tx));
                    })
                }
            },
        )
    }

    /// Restyle in place: the offer, page, deadlines and callbacks stay untouched.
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
        handle.update(move |s, _| {
            let page = match &s.offer {
                Some(offer) if offer.meeting.identity == meeting.identity => offer
                    .page
                    .min(meeting.links.chunks(3).count().saturating_sub(1)),
                _ => 0,
            };
            s.offer = Some(Offer {
                meeting,
                busy,
                failed,
                page,
            });
        });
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

    fn zoom_meeting(title: &str, count: usize) -> Reminder {
        let links = (0..count)
            .map(|i| format!("https://zoom.us/j/10000000{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let calendar = Calendar::fixture(vec![crate::fixture::event(
            title,
            crate::calendar::now() + 60,
            &links,
        )]);
        calendar.reminders()[0].clone()
    }

    fn runtime(meeting: Reminder, busy: bool, failed: bool) -> rune::Runtime<Shell> {
        let mut rt =
            App::new(crate::spec()).headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
        rt.state.reminder_fixture = Some((meeting, busy, failed));
        rt.frame(0.);
        rt
    }

    fn tree(rt: &rune::Runtime<Shell>) -> String {
        format!("{:?}", rt.accessibility_json())
    }

    fn assert_dismiss_at_fixed_rect(rt: &rune::Runtime<Shell>) {
        let elements = rt.elements();
        let find = |key: &str| {
            elements
                .iter()
                .find(|el| el.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} element"))
        };
        let card = find("reminder-card");
        let dismiss = find("reminder-dismiss");
        let relative = [
            dismiss.rect[0] - card.rect[0],
            dismiss.rect[1] - card.rect[1],
            dismiss.rect[2],
            dismiss.rect[3],
        ];
        assert!(
            (relative[0] - 330.).abs() < 0.01
                && (relative[1] - 14.).abs() < 0.01
                && relative[2] == 80.
                && relative[3] == 32.,
            "dismiss rect relative to card: {relative:?}"
        );
    }

    #[test]
    fn clock_midnight_and_noon_are_twelve() {
        assert_eq!(clock_parts(0, 5).0, "12:05");
        assert_eq!(clock_parts(0, 5).1, "AM");
        assert_eq!(clock_parts(12, 5).0, "12:05");
        assert_eq!(clock_parts(12, 5).1, "PM");
    }

    #[tear_pbt::test]
    fn clock_parts_cover_every_local_hour() {
        use tear_pbt::prelude::*;
        // Independent oracle: read the rendered 12-hour dial back to 24-hour
        // time (12 AM is hour 0, 12 PM is hour 12) instead of recomputing it.
        let read_back = |clock: &str, ampm: &str| -> (u32, u32) {
            let (hour, minute) = clock.split_once(':').expect("h:mm");
            assert_eq!(minute.len(), 2, "minute is zero-padded in {clock}");
            let hour: u32 = hour.parse().expect("rendered hour parses");
            let minute: u32 = minute.parse().expect("rendered minute parses");
            assert!((1..=12).contains(&hour), "rendered hour {hour} in {clock}");
            let hour24 = match (ampm, hour) {
                ("AM", 12) => 0,
                ("AM", hour) => hour,
                ("PM", 12) => 12,
                ("PM", hour) => hour + 12,
                _ => panic!("ampm {ampm}"),
            };
            (hour24, minute)
        };
        property(
            gens::tuple((gens::i64_range(0..=23), gens::i64_range(0..=59))),
            |_, (hour, minute)| {
                let (clock, ampm) = clock_parts(hour as u32, minute as u32);
                assert_eq!(
                    read_back(&clock, ampm),
                    (hour as u32, minute as u32),
                    "hour {hour} minute {minute} rendered as {clock} {ampm}"
                );
                let start = crate::calendar::now() + hour * 3600 + minute * 60;
                let local = LocalTime::at(start * 1000);
                let (clock, ampm) = start_clock(start);
                assert_eq!(
                    read_back(&clock, ampm),
                    (local.hour, local.minute),
                    "start {start} rendered from its local time"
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
            gens::constant_from([100, 120, 179, 180, 181, 360]),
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

    #[tear_pbt::test]
    fn themed_card_text_meets_aa_at_rest_and_hover() {
        use tear_pbt::prelude::*;
        #[derive(Debug, Default)]
        struct Seen {
            clock: bool,
            dismiss: bool,
            service: bool,
            error: bool,
            texts: usize,
        }
        fn walk(el: &El, bg: Option<Color>, hover: Option<Color>, key: &str, seen: &mut Seen) {
            let key = el.key.as_deref().unwrap_or(key);
            let bg = if el.vis.fill.a > 0.5 {
                Some(el.vis.fill)
            } else {
                bg
            };
            let painted = el.vis.hover();
            let hover = if painted.a > 0. { Some(painted) } else { hover };
            if let Some(spec) = el.text.as_ref()
                && let Some(bg) = bg
            {
                seen.texts += 1;
                seen.clock |= key == "reminder-clock";
                seen.dismiss |= key == "reminder-dismiss";
                seen.service |= key == "reminder-service" || key.starts_with("reminder-join");
                seen.error |= key == "reminder-failed";
                let ratio = |b: Color| {
                    let (x, y) = (f64::from(spec.color.luminance()), f64::from(b.luminance()));
                    (x.max(y) + 0.05) / (x.min(y) + 0.05)
                };
                for (state, b) in [("rest", bg), ("hover", hover.unwrap_or(bg))] {
                    assert!(
                        ratio(b) >= 4.5,
                        "{state} {key} {:?}: {:.2}:1",
                        spec.content.as_str(),
                        ratio(b)
                    );
                }
            }
            for child in &el.children {
                walk(child, bg, hover, key, seen);
            }
        }
        property(
            (
                gens::i64_range(1..=6),
                gens::bool(),
                gens::bool(),
                gens::bool(),
            ),
            |_, (count, busy, failed, second)| {
                let count = count as usize;
                let page = if second { 1 } else { 0 }.min(count.div_ceil(3) - 1);
                let meeting = zoom_meeting("Design review", count);
                for id in ThemeId::ALL {
                    let mut seen = Seen::default();
                    walk(
                        &card(id.theme(), &meeting, busy, failed, page, |_| {
                            TxHandler::any(|_| {})
                        }),
                        None,
                        None,
                        "",
                        &mut seen,
                    );
                    assert!(
                        seen.clock
                            && seen.dismiss
                            && seen.service
                            && seen.texts >= 5
                            && (!failed || seen.error),
                        "{id:?} count {count} busy {busy} failed {failed} page {page}: {seen:?}"
                    );
                }
            },
        )
        .example((1, true, true, false))
        .example((6, true, true, true))
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }
    #[test]
    fn scenes_render_their_cards_at_the_fixed_dismiss_rect() {
        let check = |name: &str, wanted: &[&str], unwanted: &[&str]| {
            let spec = crate::spec();
            let scene = spec.scenes.iter().find(|(n, _)| *n == name).unwrap().1;
            let mut rt = App::new(spec).headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
            scene(&mut rt.state);
            rt.frame(0.);
            assert_dismiss_at_fixed_rect(&rt);
            let tree = tree(&rt);
            for text in wanted {
                assert!(tree.contains(text), "{name} lacks {text:?}: {tree}");
            }
            for text in unwanted {
                assert!(!tree.contains(text), "{name} has {text:?}: {tree}");
            }
        };
        check(
            "calendar-reminder",
            &["Design review", "Google Meet", "Join"],
            &["Opening", "Zoom"],
        );
        check(
            "calendar-reminder-multi",
            &["Project kickoff", "Zoom 1", "Zoom 2"],
            &["1 / 1"],
        );
        check("calendar-reminder-busy", &["Opening\u{2026}"], &[]);
        check(
            "calendar-reminder-failed",
            &["Couldn't open", "meeting", "Join"],
            &["Opening"],
        );
        check(
            "calendar-reminder-three",
            &["Google Meet", "Microsoft Teams"],
            &[],
        );
        check(
            "calendar-reminder-six",
            &["1 / 2", "Google Meet 1"],
            &["Zoom 1"],
        );
        check(
            "calendar-reminder-six-failed",
            &[
                "1 / 2",
                "Couldn't open",
                "meeting",
                "Google Meet 1",
                "Google Meet 2",
                "Slack",
            ],
            &["Teams", "Zoom 1", "Opening"],
        );
        check(
            "calendar-reminder-long",
            &["Quarterly planning review"],
            &[],
        );
        // Failed and paged together: the caption fits inside the card.
        let rt = runtime(zoom_meeting("Design review", 6), false, true);
        let elements = rt.elements();
        let find_key = |key: &str| {
            elements
                .iter()
                .find(|el| el.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} element"))
        };
        let card = find_key("reminder-card");
        let _page = find_key("reminder-page");
        let _failed = find_key("reminder-failed");
        let meeting_line = elements
            .iter()
            .find(|el| el.text.as_deref() == Some("meeting"))
            .expect("caption second line");
        assert!(
            meeting_line.rect[1] + meeting_line.rect[3] <= card.rect[1] + card.rect[3] + 0.01,
            "caption fits inside card: line {meeting_line:?} card {card:?}"
        );
        // Busy controls and boundary pagers are really disabled.
        let disabled = |rt: &rune::Runtime<Shell>, key: &str| {
            rt.elements()
                .iter()
                .find(|el| el.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} element"))
                .disabled
        };
        let busy = runtime(zoom_meeting("Design review", 1), true, false);
        assert!(disabled(&busy, "reminder-dismiss"), "busy dismiss disabled");
        assert!(disabled(&busy, "reminder-join"), "busy join disabled");
        let busy_tiles = runtime(zoom_meeting("Design review", 3), true, false);
        assert!(
            disabled(&busy_tiles, "reminder-join-0"),
            "busy tiles disabled"
        );
        let paged = runtime(zoom_meeting("Design review", 6), false, false);
        assert!(
            disabled(&paged, "reminder-prev-page"),
            "first-page prev disabled"
        );
        assert!(!disabled(&paged, "reminder-next-page"), "next enabled");
    }

    #[tear_pbt::test]
    fn paging_clicks_show_the_expected_page_at_the_fixed_dismiss_rect() {
        use tear_pbt::prelude::*;
        property(
            (gens::i64_range(4..=7), gens::vec(gens::bool(), 0..16)),
            |_, (count, steps)| {
                let count = count as usize;
                let pages = count.div_ceil(3);
                let mut rt = runtime(zoom_meeting("Design review", count), false, false);
                let mut page = 0usize;
                for forward in &steps {
                    rt.click(if *forward {
                        "reminder-next-page"
                    } else {
                        "reminder-prev-page"
                    });
                    rt.frame(0.02);
                    page = if *forward {
                        (page + 1).min(pages - 1)
                    } else {
                        page.saturating_sub(1)
                    };
                    let tree = tree(&rt);
                    assert!(
                        tree.contains(&format!("{page} / {pages}", page = page + 1)),
                        "count {count} page {page}: {tree}"
                    );
                    for i in 1..=count {
                        let shown = (page * 3 + 1..=(page * 3 + 3).min(count)).contains(&i);
                        assert_eq!(
                            tree.contains(&format!("Zoom {i}")),
                            shown,
                            "count {count} page {page} destination {i}: {tree}"
                        );
                    }
                    assert_dismiss_at_fixed_rect(&rt);
                }
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }

    #[test]
    fn overlay_keeps_page_on_refresh_and_resets_on_replace() {
        let mut app = App::new(crate::spec());
        let handle = app.handle();
        let popup = Popup::install(&mut app, handle);
        let mut overlay = app.overlays.pop().unwrap().into_overlay_host();
        macro_rules! rendered {
            ($meeting:expr, $failed:expr) => {{
                Popup::show(&popup, $meeting, false, $failed, false);
                overlay.app.drain_updates();
                overlay.app.frame_split(0., 0.02);
                format!("{:?}", overlay.app.rt().accessibility_json())
            }};
        }
        let meeting = zoom_meeting("Design review", 6);
        assert!(rendered!(meeting.clone(), false).contains("1 / 2"));
        let (x, y) = overlay
            .app
            .rt()
            .find_click_point("reminder-next-page")
            .expect("next-page button");
        overlay.app.with_driver(&mut |core, driver| {
            core.pointer_move(driver, x, y);
            core.pointer_down(driver, x, y);
            core.pointer_up(driver, x, y);
        });
        overlay.app.drain_updates();
        overlay.app.frame_split(0., 0.02);
        assert!(format!("{:?}", overlay.app.rt().accessibility_json()).contains("2 / 2"));
        let refreshed = rendered!(meeting, true);
        assert!(
            refreshed.contains("Zoom 5")
                && refreshed.contains("Couldn't open")
                && refreshed.contains("2 / 2"),
            "{refreshed}"
        );
        // Theme switch while on the second page repaints in place,
        // preserving the page, offer and failure caption.
        Popup::set_theme(&popup, ThemeId::Swiss);
        let colors = &ThemeId::Swiss.theme().colors;
        let close = |a: Color, b: Color, tol: f32| {
            (a.r - b.r).abs() <= tol
                && (a.g - b.g).abs() <= tol
                && (a.b - b.b).abs() <= tol
                && (a.a - b.a).abs() <= tol
        };
        let (want_fill, want_border) = (
            Color::srgb(colors.surface),
            Color::srgb(colors.accent).alpha(0.55),
        );
        let mut repainted = false;
        for _ in 0..40 {
            overlay.app.drain_updates();
            overlay.app.frame_split(0., 0.02);
            let tree = format!("{:?}", overlay.app.rt().accessibility_json());
            assert!(
                tree.contains("2 / 2") && tree.contains("Zoom 5") && tree.contains("Couldn't open"),
                "page/offer preserved while restyling: {tree}"
            );
            repainted = overlay
                .app
                .rt()
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("reminder-card"))
                .is_some_and(|e| {
                    close(e.fill, want_fill, 0.002)
                        && e.border_color.is_some_and(|b| close(b, want_border, 0.02))
                });
            if repainted {
                break;
            }
        }
        assert!(repainted, "Swiss fill+border repainted while on page 2");
        assert!(rendered!(zoom_meeting("Replacement review", 6), false).contains("1 / 2"));
        Popup::hide(&popup);
        overlay.app.drain_updates();
        overlay.app.frame_split(0., 0.02);
        assert!(
            !format!("{:?}", overlay.app.rt().accessibility_json()).contains("Replacement review")
        );
    }
}
