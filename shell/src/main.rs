//! Desktop entry point and isolated headless scene.
#![deny(unsafe_code)]
#[cfg(test)]
mod appearance_props;
mod calendar;
#[cfg(test)]
mod calendar_props;
mod capture;
mod celebration;
mod config;
mod effects;
#[cfg(test)]
mod effects_props;
mod favicon;
#[cfg(test)]
mod favicon_props;
mod fixture;
mod form;
#[cfg(test)]
mod form_props;
mod inline_args;
#[cfg(test)]
mod inline_args_props;
mod login;
mod navigation;
#[cfg(test)]
mod navigation_props;
mod os;
#[cfg(test)]
mod overflow_props;
mod popup;
mod reminders;
#[cfg(test)]
mod replacement_tests;
mod services;
mod settings;
mod shell;
mod showcase;
mod state;
mod streamer;
#[cfg(test)]
mod streamer_props;
mod symbols;
mod theme;
mod toast;
mod update;
mod view;

use rune::{App, AppSpec, WindowOptions, WindowSpec};
use shell::Shell;
use sigil_apps::{AppRoots, Apps};
use sigil_clipboard::{Clipboard, Settings};
use sigil_core::Plugin;
use sigil_devtools::DevTools;
use sigil_processes::Processes;
use std::sync::Arc;

const SIZE: (f32, f32) = (720., 560.);

/// Headless runs replace only the machine-specific application catalog.
fn plugins(apps: impl Plugin, settings: Settings) -> Vec<Arc<dyn Plugin>> {
    vec![
        Arc::new(apps),
        Arc::new(streamer::Sigil),
        Arc::new(DevTools::default()),
        Arc::new(Clipboard::new(settings)),
    ]
}

fn spec() -> AppSpec<Shell> {
    AppSpec {
        setup: Some(|s, wake| {
            s.setup(wake);
            // A scene can open a view before setup collects the initial root search.
            if !s.stack.is_empty() {
                s.refresh_view();
            }
        }),
        poll: Some(Shell::poll),
        on_key: Some(Shell::preview_key),
        scenes: &[
            ("calendar", |s| fixture::calendar(s, false)),
            ("calendar-streamer", |s| fixture::calendar(s, true)),
            ("calendar-reminder", |s| {
                fixture::reminder(s, false, false, false)
            }),
            ("calendar-reminder-multi", |s| {
                fixture::reminder(s, true, false, false)
            }),
            ("calendar-reminder-busy", |s| {
                fixture::reminder(s, false, true, false)
            }),
            ("calendar-reminder-failed", |s| {
                fixture::reminder(s, false, false, true)
            }),
            ("calendar-reminder-three", fixture::reminder_three),
            ("calendar-reminder-six", fixture::reminder_six),
            ("calendar-reminder-six-failed", fixture::reminder_six_failed),
            ("calendar-reminder-long", fixture::reminder_long),
            ("dev", |s| fixture::search(s, "dev")),
            ("uuid", |s| fixture::search(s, "uuid")),
            ("message-command", |s| fixture::search(s, "encrypt")),
            ("dev-jwt", |s| fixture::tool(s, "jwt")),
            ("dev-timestamp", |s| fixture::tool(s, "timestamp")),
            ("dev-url", |s| fixture::tool(s, "url")),
            ("dev-json", |s| fixture::tool(s, "json")),
            ("dev-json-streamer", |s| {
                s.streamer = true;
                fixture::tool(s, "json");
            }),
            ("dev-json-clipboard", |s| fixture::tool(s, "json-clipboard")),
            ("dev-json-edit", |s| fixture::tool(s, "json-edit")),
            ("dev-json-string", |s| fixture::tool(s, "json-string")),
            ("dev-base64", |s| fixture::tool(s, "base64")),
            ("dev-clipboard", |s| fixture::tool(s, "clipboard")),
            ("dev-case", |s| fixture::tool(s, "case")),
            ("message-compose", |s| {
                fixture::message(s, "message-compose")
            }),
            ("message-keys", |s| fixture::message(s, "message-keys")),
            ("message-identity", |s| {
                fixture::message(s, "message-identity")
            }),
            ("message-path", |s| fixture::message(s, "message-path")),
            ("message-cancelled", |s| {
                fixture::message(s, "message-cancelled")
            }),
            ("message-passphrase", |s| {
                fixture::message(s, "message-passphrase")
            }),
            ("message-result", |s| fixture::message(s, "message-result")),
            ("message-masked", |s| fixture::message(s, "message-masked")),
            ("message-paste", |s| fixture::message(s, "message-paste")),
            ("message-compose-masked", |s| {
                fixture::message(s, "message-compose-masked")
            }),
            ("icons", |s| fixture::scene(s, "icons")),
            ("emoji", fixture::emoji),
            ("quicklinks", |s| fixture::scene(s, "quicklinks")),
            ("scripts-args", |s| fixture::scene(s, "scripts-args")),
            ("scripts-args-error", |s| {
                fixture::scene(s, "scripts-args-error")
            }),
            ("scripts-args-dropdown", |s| {
                fixture::scene(s, "scripts-args-dropdown")
            }),
            ("scripts-args-password", |s| {
                fixture::scene(s, "scripts-args-password")
            }),
            ("gif-grid", |s| fixture::scene(s, "gif-grid")),
            ("gif-error", |s| fixture::scene(s, "gif-error")),
            ("gif-nokey", |s| fixture::scene(s, "gif-nokey")),
            ("aws-environments", |s| {
                fixture::scene(s, "aws-environments")
            }),
            ("aws-unconfigured", |s| {
                fixture::scene(s, "aws-unconfigured")
            }),
            ("aws-waiting", |s| fixture::scene(s, "aws-waiting")),
            ("aws-error", |s| fixture::scene(s, "aws-error")),
            ("github-repos", |s| fixture::scene(s, "github-repos")),
            ("github-prs", |s| fixture::scene(s, "github-prs")),
            ("github-nokey", |s| fixture::scene(s, "github-nokey")),
            ("github-org-error", |s| {
                fixture::scene(s, "github-org-error")
            }),
            ("fixture", |s| s.shown()),
            ("update-ready", fixture::update_ready),
            ("attention", fixture::attention),
            ("streamer", |s| {
                s.shown();
                s.seed = Some(fixture::seed_clipboard);
                s.streamer = true;
            }),
            ("clipboard", |s| {
                fixture::history(s, false, fixture::seed_images)
            }),
            ("clipboard-images-streamer", |s| {
                fixture::history(s, true, fixture::seed_images)
            }),
            ("clipboard-image-saved", |s| {
                fixture::history(s, false, fixture::seed_saved_image)
            }),
            ("clipboard-image-incognito", |s| {
                fixture::history(s, false, fixture::seed_images)
            }),
            ("clipboard-image-revealed", fixture::reveal_image),
            ("clipboard-text", |s| {
                fixture::history(s, false, fixture::seed_clipboard)
            }),
            ("clipboard-text-streamer", |s| {
                fixture::history(s, true, fixture::seed_clipboard)
            }),
            ("clipboard-long-streamer", |s| {
                fixture::history(s, true, fixture::seed_long_clipboard)
            }),
            ("theme-cut-glass", |s| {
                fixture::theme(s, theme::ThemeId::CutGlass)
            }),
            ("theme-sigils", |s| {
                fixture::theme(s, theme::ThemeId::Sigils)
            }),
            ("theme-miniatures", |s| {
                fixture::theme(s, theme::ThemeId::Miniatures)
            }),
            ("theme-graphite", |s| {
                fixture::theme(s, theme::ThemeId::Graphite)
            }),
            ("theme-occult", |s| {
                fixture::theme(s, theme::ThemeId::Occult)
            }),
            ("theme-industrial", |s| {
                fixture::theme(s, theme::ThemeId::Industrial)
            }),
            ("theme-risograph", |s| {
                fixture::theme(s, theme::ThemeId::Risograph)
            }),
            ("theme-swiss", |s| fixture::theme(s, theme::ThemeId::Swiss)),
            ("theme-mon", |s| fixture::theme(s, theme::ThemeId::Mon)),
            ("theme-astral", |s| {
                fixture::theme(s, theme::ThemeId::Astral)
            }),
            ("theme-origami", |s| {
                fixture::theme(s, theme::ThemeId::Origami)
            }),
            ("theme-arcane", |s| {
                fixture::theme(s, theme::ThemeId::Arcane)
            }),
            ("theme-classic", |s| {
                fixture::theme(s, theme::ThemeId::Classic)
            }),
            ("theme-mixed", fixture::theme_mixed),
            ("symbols", |s| fixture::symbols(s, 0)),
            ("symbols-2", |s| fixture::symbols(s, 1)),
            ("theme-toast", |s| fixture::toast(s, theme::ThemeId::Swiss)),
            ("theme-reminder-swiss", |s| {
                fixture::theme_reminder(s, theme::ThemeId::Swiss)
            }),
            ("theme-reminder-swiss-busy", |s| {
                fixture::reminder(s, false, true, false);
                s.appearance.theme = theme::ThemeId::Swiss;
            }),
            ("theme-reminder-swiss-multi", |s| {
                fixture::reminder(s, true, false, false);
                s.appearance.theme = theme::ThemeId::Swiss;
            }),
            ("theme-reminder-classic", |s| {
                fixture::theme_reminder(s, theme::ThemeId::Classic)
            }),
            ("clipboard-encrypt", |s| fixture::clipboard_crypto(s, false)),
            ("clipboard-decrypt", |s| fixture::clipboard_crypto(s, true)),
        ],
        ..AppSpec::new(
            "Sigil",
            SIZE,
            || {
                let mut all = plugins(fixture::Fixture, Settings::default());
                all.push(Arc::new(sigil_emoji::Emoji::new(Default::default())));
                Shell::new(None, all, vec![])
            },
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

pub(crate) fn launcher() -> App<Shell> {
    let app = App::new(spec())
        .modifier_keys()
        // Snapshots can include Alt inherited from the launcher hotkey.
        .on_modifiers(|s, mods, _| {
            if mods != rune::Mods::ALT {
                s.cancel_preview_reveal();
            }
        })
        .on_key_capture(|s, ev, tx| {
            s.cancel_preview_reveal();
            s.settings_key(ev, tx)
        })
        .on_focus(|s, focused, tx| {
            if !focused && s.visible {
                s.hide(tx)
            }
        });
    // macOS only: re-opening the running app focuses, never toggles.
    #[cfg(target_os = "macos")]
    let app = app.on_reopen(|s, _has_visible, tx| {
        s.open_launcher(tx);
        true
    });
    app
}

fn main() {
    #[cfg(target_os = "macos")]
    if let Some(result) = login::installer_login() {
        match result {
            Ok(token) => println!("{token}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if std::env::args_os().skip(1).any(|arg| arg == "--version") {
        println!("sigil {}", update::running_version());
        return;
    }
    if std::env::var("SIGIL_SHOWCASE").as_deref() == Ok("1") {
        showcase::run();
        return;
    }
    if rune::is_headless() && std::env::args().any(|arg| arg == "--settings-fixture") {
        settings::headless();
        return;
    }
    if rune::is_headless() {
        launcher().run();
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
            launcher().args(args).run();
        } else {
            eprintln!("Headless tooling requires a debug build");
        }
        return;
    }
    let mut config = config::Config::load();
    let gif = config.gif.clone().filter(|_| config.enabled("gif"));
    let plugins = settings::desktop_plugins(&mut config);
    let manifests: Vec<_> = plugins.iter().map(|p| p.manifest()).collect();
    config.validate_plugins(&manifests);
    let capture_enabled = config.capture_enabled(&manifests);
    let appearance = config.appearance;
    let appearance_warning = config.section_errors.get("appearance").cloned();
    let desktop = settings::Desktop::new(&config, manifests, gif);
    rune::set_app_id("sigil");
    if let Err(err) = rune::set_app_icon(include_bytes!("../assets/icon/sigil.png")) {
        eprintln!("Cannot set Sigil icon: {err}");
    }
    rune::run_windows(move |_| {
        let options = options();
        let mut app = launcher()
            .windowless()
            .accessory()
            .on_clipboard_change(Shell::clipboard_changed);
        let toast = toast::Toast::install(&mut app);
        let celebration = celebration::Celebration::install(&mut app);
        let handle = app.handle();
        let popup = popup::Popup::install(&mut app, handle.clone());
        let app = app
            .init(move || {
                #[cfg(target_os = "macos")]
                let manual_open = handle.clone();
                let mut shell = Shell::new(Some(handle), plugins, config.errors);
                shell.calendar = config.calendar;
                shell.updates.settings = config.updates;
                shell.toast = Some(toast);
                shell.celebration = Some(celebration);
                shell.popup = Some(popup);
                shell.desktop = Some(desktop);
                shell.capture_enabled = capture_enabled;
                // Startup appearance (no config write): styles the panel and
                // both overlays; the warning joins the other diagnostics once.
                shell.apply_appearance(appearance);
                shell.set_appearance_warning(appearance_warning);
                // Manual cold start shows once; login/update launches stay quiet.
                #[cfg(target_os = "macos")]
                if os::launch::manual_launch() {
                    manual_open.update(|s, tx| s.open_launcher(tx));
                }
                shell
            })
            .on_quit(Shell::install_on_quit);
        [WindowSpec::from_app("sigil", app).options(options)]
    });
}

#[cfg(test)]
mod tests;
