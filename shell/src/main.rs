//! Desktop entry point and isolated headless scene.
#![forbid(unsafe_code)]
mod config;
mod effects;
mod fixture;
mod services;
mod shell;
mod state;
mod view;

use launcher_apps::{AppRoots, Apps};
use launcher_uuid::Uuids;
use rune::{App, AppSpec, WindowOptions, WindowSpec};
use shell::Shell;
use std::sync::Arc;

const SIZE: (f32, f32) = (720., 560.);

/// Headless runs replace only the machine-specific application catalog.
fn plugins(apps: impl launcher_core::Plugin) -> Vec<Arc<dyn launcher_core::Plugin>> {
    vec![Arc::new(apps), Arc::new(Uuids::new())]
}

fn spec() -> AppSpec<Shell> {
    AppSpec {
        setup: Some(Shell::setup),
        poll: Some(Shell::poll),
        scenes: &[("fixture", |s| s.shown())],
        ..AppSpec::new(
            "Launcher",
            SIZE,
            || Shell::new(None, plugins(fixture::Fixture), None),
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
        let (config, error) = config::Config::load();
        let app = App::new(spec()).windowless();
        let handle = app.handle();
        let app = app
            .init(move || {
                Shell::new(
                    Some(handle),
                    plugins(Apps::new(AppRoots::platform_default())),
                    error,
                )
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
