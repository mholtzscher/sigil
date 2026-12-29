use crate::{Shell, effects::Hide};
use rune::LoginItemStatus;
use sigil_core::{Action, Item, Payload, Services};
use std::sync::mpsc::{self, Receiver};

pub const LOGIN: &str = "\0sigil/login";
const APPROVAL: &str = "Approve Sigil in System Settings → Login Items";

#[derive(Default)]
pub struct Login {
    pub enabled: Option<bool>,
    pending: Option<Receiver<Result<LoginItemStatus, String>>>,
    queued: Option<bool>,
}

impl Login {
    pub fn item(&self) -> Option<Item> {
        let title = if self.enabled? {
            "Turn Launch at Login Off"
        } else {
            "Turn Launch at Login On"
        };
        Some(Item::new(
            "login",
            title,
            Action::new(title, Payload(LOGIN.into())),
        ))
    }
}

impl Shell {
    pub fn login_job(&mut self, toggle: bool) {
        if cfg!(debug_assertions) {
            return;
        }
        let desired = if toggle {
            let Some(on) = self.login.enabled else { return };
            Some(!on)
        } else {
            None
        };
        self.request_login(desired);
    }

    pub(crate) fn request_login(&mut self, desired: Option<bool>) {
        if self.workers.fixture || !cfg!(any(target_os = "linux", target_os = "macos")) {
            return;
        }
        // Both windows share one worker. A refresh can reuse its result, but
        // a switch changed during a read still needs to be applied afterwards.
        if self.login.pending.is_some() {
            if desired.is_some() {
                self.login.queued = desired;
            }
            return;
        }
        let (send, recv) = mpsc::channel();
        self.login.pending = Some(recv);
        let workers = self.workers.clone();
        self.workers.spawn(Box::new(move || {
            let _ = send.send(desired.map_or_else(status, set));
            workers.wake();
        }));
    }

    pub fn collect_login(&mut self, tx: &mut rune::Tx) -> bool {
        let Some(result) = self.login.pending.as_ref().and_then(|r| r.try_recv().ok()) else {
            return false;
        };
        self.login.pending = None;
        if let Some(desktop) = &self.desktop {
            desktop.login(&result);
        }
        match result {
            Ok(state) => {
                if !cfg!(debug_assertions) {
                    self.login.enabled = state.is_supported().then(|| state.is_enabled());
                }
                if state == LoginItemStatus::RequiresApproval {
                    self.feedback(APPROVAL.into(), Hide::Never, tx);
                }
            }
            Err(message) => {
                self.login.enabled = None;
                self.feedback(message, Hide::Never, tx);
            }
        }
        self.publish_sigil();
        if let Some(enabled) = self.login.queued.take() {
            self.request_login(Some(enabled));
        }
        true
    }
}

#[cfg(target_os = "macos")]
fn status() -> Result<LoginItemStatus, String> {
    Ok(rune::login_item_status())
}

#[cfg(target_os = "macos")]
fn set(enabled: bool) -> Result<LoginItemStatus, String> {
    let state = rune::set_login_item(enabled).map_err(|e| e.to_string())?;
    if state == LoginItemStatus::RequiresApproval {
        let _ = rune::login_item::open_settings();
    }
    Ok(state)
}

#[cfg(target_os = "macos")]
pub(crate) fn installer_login() -> Option<Result<&'static str, String>> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if !args.iter().any(|arg| arg == "--installer-login") {
        return None;
    }
    // Unlike the interactive toggle, the installer must never open System Settings.
    let apply = |enabled: bool| -> Result<LoginItemStatus, String> {
        let wanted = if enabled {
            LoginItemStatus::Enabled
        } else {
            LoginItemStatus::Disabled
        };
        if rune::login_item_status() == wanted {
            return Ok(wanted);
        }
        rune::set_login_item(enabled).map_err(|e| e.to_string())?;
        let verified = rune::login_item_status();
        (verified == wanted || (enabled && verified == LoginItemStatus::RequiresApproval))
            .then_some(verified)
            .ok_or_else(|| format!("sigil: login still {verified:?}, expected {wanted:?}"))
    };
    let usage = Err("usage: sigil --installer-login status|enable|disable".to_string());
    let result = match args.as_slice() {
        [_, flag, verb] if flag == "--installer-login" => match verb.to_str() {
            Some("status") => Ok(rune::login_item_status()),
            Some("enable") => apply(true),
            Some("disable") => apply(false),
            _ => usage,
        },
        _ => usage,
    };
    Some(result.and_then(|state| match state {
        LoginItemStatus::Enabled => Ok("enabled"),
        LoginItemStatus::Disabled => Ok("disabled"),
        LoginItemStatus::RequiresApproval => Ok("requires-approval"),
        _ => Err("sigil: launch at login unavailable".into()),
    }))
}

#[cfg(not(target_os = "macos"))]
fn systemctl(action: &str) -> Result<std::process::Output, String> {
    std::process::Command::new("systemctl")
        .args(["--user", action, "sigil.service"])
        .output()
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "macos"))]
fn status() -> Result<LoginItemStatus, String> {
    let output = systemctl("is-enabled")?;
    parse_status(
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
}

#[cfg(not(target_os = "macos"))]
fn parse_status(stdout: &str, stderr: &str) -> Result<LoginItemStatus, String> {
    let error = stderr.trim();
    match stdout.trim() {
        "enabled" | "enabled-runtime" | "alias" => Ok(LoginItemStatus::Enabled),
        "disabled" | "linked" | "linked-runtime" | "static" | "indirect" | "masked"
        | "masked-runtime" | "generated" | "transient" => Ok(LoginItemStatus::Disabled),
        "not-found" => Ok(LoginItemStatus::NotFound),
        // A missing bus socket can also produce "No such file or directory".
        "" if !error.contains("connect to bus")
            && (error.contains("not found") || error.contains("No such file")) =>
        {
            Ok(LoginItemStatus::NotFound)
        }
        _ if !error.is_empty() => Err(error.to_owned()),
        "" => Err("systemctl returned no login status".into()),
        state => Err(format!("systemctl reported \"{state}\"")),
    }
}

#[cfg(not(target_os = "macos"))]
fn set(enabled: bool) -> Result<LoginItemStatus, String> {
    let output = systemctl(if enabled { "enable" } else { "disable" })?;
    if !output.status.success() {
        return Err(format!(
            "Launch at Login failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    status()
}

#[cfg(all(test, not(target_os = "macos")))]
#[test]
fn login_service_status() {
    use LoginItemStatus::{Disabled, Enabled, NotFound};
    for state in ["enabled", "enabled-runtime", "alias"] {
        assert_eq!(parse_status(&format!("{state}\n"), ""), Ok(Enabled));
    }
    for state in [
        "disabled",
        "linked",
        "linked-runtime",
        "static",
        "indirect",
        "masked",
        "masked-runtime",
        "generated",
        "transient",
    ] {
        assert_eq!(parse_status(state, ""), Ok(Disabled));
    }
    assert_eq!(parse_status("not-found", ""), Ok(NotFound));
    for error in ["Unit sigil.service not found", "No such file or directory"] {
        assert_eq!(parse_status("", error), Ok(NotFound));
    }
    for (state, error) in [
        ("unknown", "unexpected status"),
        ("", "Failed to connect to bus: No such file or directory"),
        ("", "Failed to connect to bus: No medium found"),
        ("bad", "invalid unit file"),
    ] {
        assert_eq!(
            parse_status(state, &format!(" {error}\n")),
            Err(error.to_owned())
        );
    }
    for state in ["bad", "unknown"] {
        assert_eq!(
            parse_status(&format!(" {state}\n"), " "),
            Err(format!("systemctl reported \"{state}\""))
        );
    }
    assert_eq!(
        parse_status("", ""),
        Err("systemctl returned no login status".into())
    );
}

#[test]
fn failed_login_refresh_clears_cached_item() {
    let mut rt =
        rune::App::new(crate::spec()).headless_runtime(crate::SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    for enabled in [true, false] {
        rt.state.login.enabled = Some(enabled);
        assert!(rt.state.login.item().is_some());
        let (send, recv) = mpsc::channel();
        rt.state.login.pending = Some(recv);
        send.send(Err("Login status unavailable".into())).unwrap();
        rt.frame(0.02);
        assert!(rt.state.login.item().is_none());
        assert_eq!(
            rt.state.hud.as_ref().unwrap().message,
            "Login status unavailable"
        );
    }
}
