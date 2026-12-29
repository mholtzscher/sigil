//! Stateful checks for live appearance changes: applying a theme or an
//! appearance warning must preserve query, selection, diagnostics and
//! overlay content, and restyle installed overlays in place.
use super::*;
use rune::{Color, Env, OverlayHandle};
use std::sync::{Arc, Mutex};
use tear_pbt::prelude::*;

const WARNINGS: [Option<&str>; 3] = [
    None,
    Some("Invalid appearance settings"),
    Some("Expected an [appearance] table"),
];

#[derive(Clone, Copy, Debug)]
enum Step {
    Apply(u8),
    Warn(u8),
    Errors(u8),
    Toast(u8),
    Popup(u8),
}

use Step::*;

fn appearance(index: u8) -> crate::theme::Appearance {
    let theme = crate::theme::ThemeId::ALL[index as usize % 13];
    let icon_set = (index % 2 == 1).then(|| crate::theme::ThemeId::ALL[(index as usize + 1) % 13]);
    crate::theme::Appearance { theme, icon_set }
}

fn popup_meeting() -> crate::calendar::Reminder {
    let now = crate::calendar::now();
    crate::calendar::Calendar::fixture(vec![crate::fixture::event(
        "Design review",
        now + 600,
        "https://meet.google.com/abc-defg-hij",
    )])
    .reminders()[0]
        .clone()
}

fn toast_theme(
    handle: &OverlayHandle<toast::Toast>,
    drain: impl FnOnce(),
) -> Option<crate::theme::ThemeId> {
    let slot = Arc::new(Mutex::new(None));
    let captured = slot.clone();
    handle.update(move |s, _| *captured.lock().unwrap() = Some(s.theme));
    drain();
    *slot.lock().unwrap()
}

fn popup_theme(
    handle: &OverlayHandle<popup::Popup>,
    drain: impl FnOnce(),
) -> Option<crate::theme::ThemeId> {
    let slot = Arc::new(Mutex::new(None));
    let captured = slot.clone();
    handle.update(move |s, _| *captured.lock().unwrap() = Some(s.theme));
    drain();
    *slot.lock().unwrap()
}

fn close(a: Color, b: Color, tol: f32) -> bool {
    (a.r - b.r).abs() <= tol
        && (a.g - b.g).abs() <= tol
        && (a.b - b.b).abs() <= tol
        && (a.a - b.a).abs() <= tol
}

#[tear_pbt::test]
fn appearance_steps_preserve_state_and_restyling_overlays() {
    let steps = gens::vec(
        gens::constant_from([
            Apply(0),
            Apply(1),
            Apply(5),
            Apply(12),
            Warn(0),
            Warn(1),
            Warn(2),
            Errors(0),
            Errors(1),
            Toast(0),
            Toast(1),
            Popup(0),
            Popup(1),
        ]),
        1..=10,
    );
    let report = property(steps, |cx, steps| {
        let mut rt = crate::launcher()
            .with_state(Shell::new(
                None,
                vec![Arc::new(fixture::PreviewRows::Theme)],
                vec!["Other error".into()],
            ))
            .headless_runtime(SIZE, Env::new(true, 1.));
        rt.frame(0.);
        // Real overlay hosts, drained separately (the main runtime skips them).
        let mut app = App::new(crate::spec());
        let shell_handle = app.handle();
        let toast_handle = toast::Toast::install(&mut app);
        let popup_handle = popup::Popup::install(&mut app, shell_handle);
        let mut popup_host = app.overlays.pop().unwrap().into_overlay_host();
        let mut toast_host = app.overlays.pop().unwrap().into_overlay_host();
        rt.state.toast = Some(toast_handle.clone());
        rt.state.popup = Some(popup_handle.clone());
        toast::Toast::show(&toast_handle, "Quicklink saved".into());
        popup::Popup::show(&popup_handle, popup_meeting(), false, false, true);
        macro_rules! drain {
            () => {{
                toast_host.app.drain_updates();
                toast_host.app.frame_split(0., 0.02);
                popup_host.app.drain_updates();
                popup_host.app.frame_split(0., 0.02);
            }};
        }
        drain!();
        rt.state.input.text = "clip".into();
        rt.state.list.index = 1;
        rt.frame(0.02);
        let selected = rt.state.list.selected().map(|h| h.item.clone());
        let base_titles: Vec<String> = rt
            .state
            .root_hits
            .iter()
            .filter(|h| h.data.title != "Other error")
            .map(|h| h.data.title.clone())
            .collect();
        assert!(!base_titles.is_empty(), "fixture rows collected");
        let mut model = rt.state.appearance;
        let mut warning: Option<String> = None;
        let mut other = true;
        let mut toast_on = true;
        let mut popup_on = true;
        for step in steps {
            match step {
                Apply(index) => {
                    model = appearance(index);
                    rt.update(|s, _| s.apply_appearance(model));
                }
                Warn(index) => {
                    warning = WARNINGS[index as usize % 3].map(str::to_owned);
                    let value = warning.clone();
                    rt.update(move |s, _| s.set_appearance_warning(value));
                }
                Errors(index) => {
                    other = index % 2 == 0;
                    let errors = if other {
                        vec!["Other error".to_string()]
                    } else {
                        Vec::new()
                    };
                    rt.update(move |s, _| s.set_errors(errors));
                }
                Toast(0) => {
                    toast_on = true;
                    toast::Toast::show(&toast_handle, "Quicklink saved".into());
                }
                Toast(_) => {
                    toast_on = false;
                    toast::Toast::dismiss(&toast_handle);
                }
                Popup(0) => {
                    popup::Popup::show(&popup_handle, popup_meeting(), false, false, !popup_on);
                    popup_on = true;
                }
                Popup(_) => {
                    popup_on = false;
                    popup::Popup::hide(&popup_handle);
                }
            }
            rt.frame(0.02);
            drain!();
            cx.collect(format!("{step:?}"));
            assert_eq!(
                rt.state.appearance, model,
                "applied appearance after {step:?}"
            );
            assert_eq!(
                rt.state.input.text, "clip",
                "query preserved after {step:?}"
            );
            assert_eq!(
                rt.state.list.selected().map(|h| h.item.clone()),
                selected,
                "selection preserved after {step:?}"
            );
            let diagnostics = rt.state.diagnostics();
            let warning_count = warning
                .as_ref()
                .map_or(0, |w| diagnostics.iter().filter(|d| *d == w).count());
            assert_eq!(
                warning_count,
                warning.as_ref().map_or(0, |_| 1),
                "warning exactly once after {step:?}"
            );
            assert_eq!(
                diagnostics.contains(&"Other error".to_string()),
                other,
                "other diagnostic preserved after {step:?}"
            );
            let row_titles: Vec<String> = rt
                .state
                .root_hits
                .iter()
                .filter(|h| {
                    h.data.title != "Other error"
                        && !WARNINGS.contains(&Some(h.data.title.as_str()))
                })
                .map(|h| h.data.title.clone())
                .collect();
            assert_eq!(
                row_titles, base_titles,
                "rows preserved (no re-search) after {step:?}"
            );
            assert_eq!(
                toast_theme(&toast_handle, || {
                    toast_host.app.drain_updates();
                    toast_host.app.frame_split(0., 0.02);
                }),
                Some(model.theme),
                "toast theme after {step:?}"
            );
            assert_eq!(
                popup_theme(&popup_handle, || {
                    popup_host.app.drain_updates();
                    popup_host.app.frame_split(0., 0.02);
                }),
                Some(model.theme),
                "popup theme after {step:?}"
            );
            drain!();
            let toast_tree = format!("{:?}", toast_host.app.rt().accessibility_json());
            assert_eq!(
                toast_tree.contains("Quicklink saved"),
                toast_on,
                "toast visibility after {step:?}"
            );
            let popup_tree = format!("{:?}", popup_host.app.rt().accessibility_json());
            assert_eq!(
                popup_tree.contains("Design review"),
                popup_on,
                "popup offer after {step:?}"
            );
            // Painted proof, not just stored state: visible overlays must
            // actually draw in the applied theme's roles.
            let colors = &model.theme.theme().colors;
            // Fill changes animate between frames, so settle (bounded)
            // until the presented tree shows the applied role.
            if toast_on {
                let expected = Color::srgb(colors.surface);
                let mut painted = None;
                for _ in 0..30 {
                    toast_host.app.drain_updates();
                    toast_host.app.frame_split(0., 0.02);
                    painted = toast_host
                        .app
                        .rt()
                        .elements()
                        .into_iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some("toast-card"))
                        .map(|e| e.fill);
                    if painted.is_some_and(|p| close(p, expected, 0.002)) {
                        break;
                    }
                }
                assert!(
                    painted.is_some_and(|p| close(p, expected, 0.002)),
                    "toast painted fill after {step:?}: {painted:?} ~= {expected:?}"
                );
            }
            if popup_on {
                let expected_fill = Color::srgb(colors.surface);
                let expected_border = Color::srgb(colors.accent).alpha(0.55);
                let mut painted = None;
                for _ in 0..40 {
                    popup_host.app.drain_updates();
                    popup_host.app.frame_split(0., 0.02);
                    painted = popup_host
                        .app
                        .rt()
                        .elements()
                        .into_iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some("reminder-card"))
                        .map(|e| (e.fill, e.border_color));
                    if painted.is_some_and(|(f, b)| {
                        close(f, expected_fill, 0.002)
                            && b.is_some_and(|b| close(b, expected_border, 0.02))
                    }) {
                        break;
                    }
                }
                assert!(
                    painted.is_some_and(|(f, b)| {
                        close(f, expected_fill, 0.002)
                            && b.is_some_and(|b| close(b, expected_border, 0.02))
                    }),
                    "reminder painted fill/border after {step:?}: {painted:?}"
                );
            }
        }
    })
    .runs(12)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[test]
fn warning_dedups_against_startup_and_replaced_errors() {
    let warning = "Invalid appearance settings";
    let mut shell = Shell::new(None, vec![], vec![warning.into(), "Other error".into()]);
    shell.set_appearance_warning(Some(warning.into()));
    assert_eq!(
        shell
            .diagnostics()
            .iter()
            .filter(|d| d.as_str() == warning)
            .count(),
        1
    );
    shell.set_errors(vec![warning.into(), "Other error".into()]);
    assert_eq!(
        shell
            .diagnostics()
            .iter()
            .filter(|d| d.as_str() == warning)
            .count(),
        1,
        "warning survives set_errors once"
    );
    assert!(shell.diagnostics().contains(&"Other error".to_string()));
    shell.set_appearance_warning(None);
    assert_eq!(shell.appearance_warning(), None);
    assert!(
        !shell.diagnostics().contains(&warning.to_string()),
        "cleared warning leaves no stale hit"
    );
    assert!(shell.diagnostics().contains(&"Other error".to_string()));
    // Collisions: ordinary items sharing the warning title/key survive —
    // a fixture item keyed config/appearance and a shell item keyed quit.
    use sigil_core::{Action, Effect, Hit, Item, ItemRef, PluginId, Stratum};
    let ordinary = |plugin: &'static str, key: &'static str| Hit {
        item: ItemRef {
            plugin: PluginId(plugin),
            key: key.into(),
        },
        data: Arc::new(Item::new(
            key,
            warning,
            Action::new("Open", Effect::Hud("opened".into())),
        )),
        stratum: Stratum::Normal,
        score: 0,
    };
    shell
        .root_hits
        .push(ordinary("fixture", "config/appearance"));
    shell.root_hits.push(ordinary("shell", "quit"));
    let titled = |s: &Shell| {
        s.root_hits
            .iter()
            .filter(|h| h.data.title == warning)
            .count()
    };
    shell.set_appearance_warning(Some(warning.into()));
    assert_eq!(titled(&shell), 3, "warning joins, collisions intact");
    shell.set_appearance_warning(None);
    assert_eq!(titled(&shell), 2, "only the shell diagnostic was removed");
}
