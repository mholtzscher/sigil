//! macOS status-bar item owned by `Desktop`, created in `Desktop::start` on
//! the UI thread; the settings worker refreshes it from live bindings.

use super::Active;
use crate::Shell;
use rune::AppHandle;
#[cfg(target_os = "macos")]
use rune::Tray;
#[cfg(any(target_os = "macos", test))]
use rune::TrayItem;
#[cfg(target_os = "macos")]
use rune::{TrayEvent, TrayIcon, TraySpec};
use std::sync::Arc;

/// Retained tray handle. Linux rune::Tray is not Send and cannot be
/// captured by the settings worker, so off macOS this is an inert Send
/// placeholder that is never constructed (install returns None).
#[cfg(target_os = "macos")]
pub(super) type Handle = Arc<Tray>;
#[cfg(not(target_os = "macos"))]
pub(super) type Handle = Arc<()>;
#[cfg(target_os = "macos")]
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// Menu for the bindings live in `active`: only the main binding appears,
/// as a display-only label suffix (no native key equivalent registered).
#[cfg(any(target_os = "macos", test))]
pub(super) fn menu(active: &Active) -> Vec<TrayItem> {
    let show = match active.get(&None) {
        Some((shortcut, _)) => format!("Show Sigil \u{2014} {}", shortcut.menu_display()),
        None => "Show Sigil".into(),
    };
    vec![
        TrayItem::action("show", show),
        TrayItem::action("settings", "Settings\u{2026}"),
        TrayItem::Separator,
        TrayItem::action("finder", "Show in Finder"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Sigil"),
    ]
}

pub(super) fn refresh(tray: &Option<Handle>, active: &Active) {
    #[cfg(target_os = "macos")]
    if let Some(tray) = tray {
        tray.set_menu(menu(active));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (tray, active);
}

#[cfg(target_os = "macos")]
pub(super) fn running_bundle(exe: &Path) -> PathBuf {
    exe.ancestors()
        .find(|bundle| {
            bundle.extension() == Some(OsStr::new("app"))
                && exe
                    .strip_prefix(bundle)
                    .is_ok_and(|rel| rel.iter().count() == 3 && rel.starts_with("Contents/MacOS"))
        })
        .map_or_else(|| exe.to_path_buf(), Path::to_path_buf)
}

#[cfg(target_os = "macos")]
pub(super) fn install(panel: AppHandle<Shell>) -> Option<Handle> {
    let icon = TrayIcon::from_png_resized(include_bytes!("../../../assets/icon/sigil.png"), 44)
        .inspect_err(|e| eprintln!("Could not load Sigil tray icon: {e}"))
        .ok()?;
    let bundle = std::env::current_exe().ok().map(|exe| running_bundle(&exe));
    let spec = TraySpec::new("sigil", "Sigil", icon)
        .tooltip("Sigil")
        .menu_on_primary_click(true)
        .menu(menu(&Active::new()));
    Tray::new(spec, move |event| {
        let TrayEvent::Menu(id) = event else { return };
        let bundle = bundle.clone();
        panel.update(move |shell, tx| match id.as_str() {
            "show" => shell.open_launcher(tx),
            "settings" => shell.open_settings(tx),
            "finder" => {
                if let Some(bundle) = &bundle
                    && let Err(e) = tx.reveal_path(bundle)
                {
                    eprintln!("Could not reveal Sigil in Finder: {e}");
                }
            }
            "quit" => tx.request_quit(),
            _ => {}
        });
    })
    .inspect_err(|e| eprintln!("Could not create Sigil tray item: {e}"))
    .ok()
    .map(Arc::new)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn install(_panel: AppHandle<Shell>) -> Option<Handle> {
    None
}

#[cfg(test)]
mod tests {
    use super::menu;
    #[cfg(target_os = "macos")]
    use super::running_bundle;
    use crate::settings::desktop::Active;
    use rune::{Shortcut, ShortcutId, tray::ResolvedTrayItem};
    use sigil_core::{CommandId, CommandRef, PluginId};
    #[cfg(target_os = "macos")]
    use std::path::PathBuf;
    use tear_pbt::prelude::*;

    #[tear_pbt::test]
    fn tray_menu_shows_only_registered_main() {
        property(
            (
                gens::constant_from([None, Some("alt+space"), Some("mod+q"), Some("f5")]),
                gens::vec(gens::constant_from(["ctrl+b", "ctrl+c"]), 0..=2),
            ),
            |_cx, (main, commands)| {
                let mut active = Active::new();
                for &spec in &commands {
                    let owner = CommandRef {
                        plugin: PluginId("t"),
                        command: CommandId(spec),
                    };
                    active.insert(Some(owner), (spec.parse().unwrap(), ShortcutId(1)));
                }
                if let Some(spec) = main {
                    active.insert(None, (spec.parse().unwrap(), ShortcutId(99)));
                }
                let items = menu(&active);
                assert!(items.iter().all(|i| i.key_equivalent_shortcut().is_none()));
                let (id, label) = match items.first().map(|i| i.resolve()) {
                    Some(ResolvedTrayItem::Action { id, label, .. }) => (id, label),
                    _ => panic!("first tray item must be the show action"),
                };
                assert_eq!(id, "show", "show action id");
                match main {
                    Some(spec) => {
                        let display = spec.parse::<Shortcut>().unwrap().menu_display();
                        assert!(
                            label.starts_with("Show Sigil") && label.contains(&display),
                            "{label:?} must display registered main {display:?}"
                        );
                        for &spec in &commands {
                            let other = spec.parse::<Shortcut>().unwrap().menu_display();
                            assert!(other == display || !label.contains(&other));
                        }
                    }
                    None => assert_eq!(label, "Show Sigil", "no main binding stays plain"),
                }
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }

    #[cfg(target_os = "macos")]
    #[tear_pbt::test]
    fn finder_target_is_running_bundle() {
        property(
            (
                gens::constant_from([("/Applications", "Sigil"), ("/x/y", "Foo")]),
                gens::u8_range(0..=3),
            ),
            |_cx, ((dir, app), shape)| {
                let bundle = PathBuf::from(dir).join(format!("{app}.app"));
                let exe = match shape {
                    0 => bundle.join("Contents/MacOS").join(app),
                    1 => bundle.join(app),
                    2 => bundle.join("Contents").join(app),
                    _ => PathBuf::from(dir).join("Contents/MacOS").join(app),
                };
                let expected = if shape == 0 { bundle } else { exe.clone() };
                assert_eq!(running_bundle(&exe), expected, "bundle for {exe:?}");
            },
        )
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }
}
