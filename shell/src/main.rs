//! Desktop entry point and isolated headless scene.
#![deny(unsafe_code)]
mod capture;
mod config;
mod effects;
mod fixture;
mod navigation;
mod os;
mod services;
mod shell;
mod state;
mod streamer;
mod view;

use launcher_apps::{AppRoots, Apps};
use launcher_clipboard::{Clipboard, Settings};
use launcher_core::Plugin;
use launcher_uuid::Uuids;
use rune::{App, AppSpec, WindowOptions, WindowSpec};
use shell::Shell;
use std::sync::Arc;

const SIZE: (f32, f32) = (720., 560.);

/// Headless runs replace only the machine-specific application catalog.
fn plugins(apps: impl Plugin, settings: Settings) -> Vec<Arc<dyn Plugin>> {
    vec![
        Arc::new(apps),
        Arc::new(streamer::Launcher),
        Arc::new(Uuids::new()),
        Arc::new(Clipboard::new(settings)),
    ]
}

fn spec() -> AppSpec<Shell> {
    AppSpec {
        setup: Some(Shell::setup),
        poll: Some(Shell::poll),
        scenes: &[
            ("fixture", |s| s.shown()),
            ("streamer", |s| {
                s.shown();
                s.seed_clipboard = true;
                s.streamer = true;
            }),
            ("clipboard", |s| {
                s.shown();
                s.seed_clipboard = true;
            }),
        ],
        ..AppSpec::new(
            "Launcher",
            SIZE,
            || Shell::new(None, plugins(fixture::Fixture, Settings::default()), vec![]),
            view::panel,
        )
    }
}

fn options() -> WindowOptions {
    if cfg!(target_os = "macos") {
        WindowOptions::launcher_panel()
    } else {
        WindowOptions::default()
            .visible(false)
            .borderless(true)
            .transparent(true)
    }
}

fn main() {
    if rune::is_headless() {
        App::new(spec()).run();
        return;
    }
    // A scene alone is normally interactive. Keep all tooling invocations isolated,
    // even when the release build omits Rune's CLI parser.
    if std::env::args_os()
        .skip(1)
        .any(|a| a.as_encoded_bytes().starts_with(b"--"))
    {
        if cfg!(debug_assertions) {
            let args = std::env::args()
                .skip(1)
                .chain(["--frames".into(), "1".into()]);
            App::new(spec()).args(args).run();
        } else {
            eprintln!("Headless tooling requires a debug build");
        }
        return;
    }
    rune::run_windows(|_| {
        let options = options();
        let mut config = config::Config::load();
        let plugins = plugins(
            Apps::new(AppRoots::platform_default()),
            std::mem::take(&mut config.clipboard),
        );
        let manifests: Vec<_> = plugins.iter().map(|p| p.manifest()).collect();
        config.validate_plugins(&manifests);
        let bindings = config.bindings(&manifests);
        let mut app = App::new(spec()).windowless();
        if config.capture_enabled(&manifests) {
            app = app.on_clipboard_change(Shell::clipboard_changed);
        }
        let handle = app.handle();
        let app = app
            .init(move || {
                let mut shell = Shell::new(Some(handle), plugins, config.errors);
                shell.bindings = bindings;
                shell
            })
            .global_shortcut(&config.hotkey, Shell::toggle)
            .on_focus(|s, focused, tx| {
                if !focused && s.visible {
                    s.hide(tx)
                }
            });
        [WindowSpec::from_app("launcher", app).options(options)]
    });
}

#[cfg(test)]
mod tests;
