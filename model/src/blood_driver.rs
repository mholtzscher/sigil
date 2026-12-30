//! Test-only driver for the native Blood fixture binary: JSON-lines in/out, no launcher code.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World, expect_eq};
use tempfile::TempDir;

const STEMS: [&str; 4] = ["Calculator", "Calendar", "Notes", "Terminal"];
const HIDDEN: &str = "hidden";
const WAITING: &str = "waiting";
const CURRENT: &str = "current";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Response {
    pub state: String,
    pub generation: u64,
    pub selected: Option<String>,
    pub launched: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Hotkey,
    Edit(String),
    ReplyCurrent,
    ReplyStale,
    Up,
    Down,
    Refresh,
    Escape,
    Accept,
}

fn fail(name: &str, msg: impl Into<String>) -> Failure {
    Failure::assert(name.to_owned(), msg)
}
fn fixture_path(s: &str) -> Option<&str> {
    let p = s.strip_prefix("apps/").unwrap_or(s);
    STEMS.iter().any(|x| p.contains(x)).then_some(p)
}

/// Fixture process; `last` is its latest response, `superseded` the
/// generations issued before the current one (valid queued replies).
pub struct Driver {
    child: Option<Child>,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    _home: TempDir,
    pub last: Response,
    superseded: Vec<u64>,
}
impl Drop for Driver {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Driver {
    fn open() -> Result<Self, Failure> {
        let binary = PathBuf::from(std::env::var_os("SIGIL_BLOOD_DRIVER").unwrap_or_default());
        expect_eq!("driver-path", binary.is_absolute(), true);
        let root = tempfile::tempdir().map_err(|e| fail("driver-home", e.to_string()))?;
        let home = root.path().join("home");
        for stem in STEMS {
            let app = home.join("Applications").join(format!("{stem}.app"));
            fs::create_dir_all(&app).map_err(|e| fail("driver-home", e.to_string()))?;
        }
        fs::write(home.join(".sigil-fixture"), "")
            .map_err(|e| fail("driver-home", e.to_string()))?;
        let (cfg_dir, data_dir, cache_dir) = (
            home.join("xdg-config"),
            home.join("xdg-data"),
            home.join("xdg-cache"),
        );
        for dir in [&cfg_dir, &data_dir, &cache_dir] {
            fs::create_dir_all(dir).map_err(|e| fail("driver-home", e.to_string()))?;
        }
        let mut child = Command::new(&binary)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .current_dir(&home)
            .env("HOME", &home)
            .env("CFFIXED_USER_HOME", &home)
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .env("XDG_CACHE_HOME", &cache_dir)
            .env("SIGIL_BLOOD_DRIVER", &binary)
            .spawn()
            .map_err(|e| fail("driver-spawn", e.to_string()))?;
        let mut d = Self {
            stdin: BufWriter::new(child.stdin.take().expect("fixture stdin")),
            stdout: BufReader::new(child.stdout.take().expect("fixture stdout")),
            child: Some(child),
            _home: root,
            last: Response::default(),
            superseded: vec![],
        };
        d.send("reset", "", 0)?;
        Ok(d)
    }
    fn request<R: serde::de::DeserializeOwned>(
        &mut self,
        req: serde_json::Value,
    ) -> Result<R, Failure> {
        writeln!(self.stdin, "{req}").map_err(|e| fail("driver-request", e.to_string()))?;
        self.stdin
            .flush()
            .map_err(|e| fail("driver-request", e.to_string()))?;
        let mut line = String::new();
        match self.stdout.read_line(&mut line) {
            Err(e) => return Err(fail("driver-response", e.to_string())),
            Ok(0) => return Err(fail("driver-response", "closed")),
            Ok(_) => {}
        }
        serde_json::from_str(line.trim()).map_err(|e| fail("response-decode", e.to_string()))
    }
    fn send(&mut self, event: &str, text: &str, generation: u64) -> Result<Response, Failure> {
        let req = serde_json::json!({"event": event, "text": text, "generation": generation});
        let resp: Response = self.request(req)?;
        if !self.last.state.is_empty() && resp.generation != self.last.generation {
            self.superseded.push(self.last.generation);
        }
        self.last = resp.clone();
        Ok(resp)
    }
    fn apply(&mut self, a: &Action) -> Result<Response, Failure> {
        let stale = *self.superseded.last().unwrap_or(&self.last.generation);
        let (event, text, generation) = match a {
            Action::Hotkey => ("hotkey", "", 0),
            Action::Edit(t) => ("type", t.as_str(), 0),
            Action::Up => ("up", "", 0),
            Action::Down => ("down", "", 0),
            Action::Refresh => ("refresh", "", 0),
            Action::Escape => ("escape", "", 0),
            Action::Accept => ("enter", "", 0),
            Action::ReplyCurrent => ("reply", "", self.last.generation),
            Action::ReplyStale => ("reply", "", stale),
        };
        self.send(event, text, generation)
    }
}

pub struct BloodDriverTest;
impl Host for BloodDriverTest {
    type App = Driver;
    type Action = Action;
    type Reply = Response;
    type Snap = Value;
    fn open(&self, _: &HostCtx) -> Result<Driver, Failure> {
        Driver::open()
    }
    fn act(&self, app: &mut Driver, a: Action, _: &HostCtx) -> Result<Response, Failure> {
        app.apply(&a)
    }
}

#[derive(Default, Serialize)]
pub struct State {
    prev: Response,
    accept_pending: bool,
    query: String,
}

impl Test for BloodDriverTest {
    type State = State;
    type Action = Action;
    fn info(&self) -> TestInfo {
        TestInfo {
            id: "blood-driver".into(),
            max_steps: Some(14),
            hosts: self.hosts().names(),
            ..Default::default()
        }
    }
    fn hosts(&self) -> Hosts {
        Hosts::new().host("blood", Self)
    }
    fn state(&self) -> State {
        State::default()
    }
    fn choices(&self, w: &World<'_, State>) -> Vec<Choice<Action>> {
        let app = w.app::<Driver>("blood");
        let mut v = vec![
            Choice::exact(Action::Hotkey).weight(3),
            Choice::exact(Action::Accept).weight(3),
            Choice::exact(Action::Escape).weight(2),
            Choice::exact(Action::Refresh).weight(2),
            Choice::exact(Action::Up).weight(2),
            Choice::exact(Action::Down).weight(2),
        ];
        for t in ["", "term", "calc", "ca", "xyz"] {
            v.push(Choice::exact(Action::Edit(t.to_string())).weight(2));
        }
        let reply_w = if app.last.state == WAITING { 5 } else { 1 };
        v.push(Choice::exact(Action::ReplyCurrent).weight(reply_w));
        if !app.superseded.is_empty() {
            v.push(Choice::exact(Action::ReplyStale).weight(3));
        }
        v
    }
    fn act(&self, w: &mut World<'_, State>, action: Action) -> Result<(), Failure> {
        w.state.prev = w.app::<Driver>("blood").last.clone();
        match &action {
            Action::Accept => w.state.accept_pending = w.state.prev.state == WAITING,
            Action::Edit(text) if w.state.prev.state != HIDDEN => {
                w.state.query.clone_from(text);
                w.state.accept_pending = false;
            }
            Action::Hotkey | Action::Escape => w.state.accept_pending = false,
            _ => {}
        }
        w.send("blood", action);
        Ok(())
    }
    fn reply(
        &self,
        w: &mut World<'_, State>,
        sent: &tear_host::Sent,
        reply: Value,
    ) -> Result<(), Failure> {
        let action: Action = sent.decode()?;
        let resp: Response =
            serde_json::from_value(reply).map_err(|e| fail("response-decode", e.to_string()))?;
        let ps = w.state.prev.state.clone();
        let pg = w.state.prev.generation;
        let (psel, pending) = (w.state.prev.selected.clone(), w.state.accept_pending);
        let no_hit = w.state.query == "xyz";
        let got = (resp.state.as_str(), resp.launched.as_deref());
        let got3 = (got.0, resp.selected.as_deref(), got.1);
        let want = psel.as_deref().and_then(fixture_path);
        let want_state = if want.is_some() { HIDDEN } else { CURRENT };
        expect_eq!("no-error", resp.error.as_deref(), None::<&str>);
        if resp.state == HIDDEN {
            expect_eq!("hidden-blank", resp.selected.as_deref(), None::<&str>);
        }
        if ps == HIDDEN && action != Action::Hotkey {
            expect_eq!("hidden-stays-hidden", resp.state.as_str(), HIDDEN);
        }
        match (&action, ps.as_str()) {
            (Action::ReplyStale, _) => {
                expect_eq!(
                    "stale-noop",
                    got3,
                    (ps.as_str(), psel.as_deref(), None::<&str>)
                );
                expect_eq!("stale-generation", resp.generation, pg);
            }
            (Action::ReplyCurrent, WAITING) => {
                if pending && no_hit {
                    expect_eq!(
                        "pending-no-hit",
                        got3,
                        (CURRENT, None::<&str>, None::<&str>)
                    );
                } else if pending {
                    expect_eq!("pending-accept-launches", resp.launched.is_some(), true);
                } else {
                    expect_eq!("reply-current", got, (CURRENT, None::<&str>));
                }
            }
            (Action::ReplyCurrent, CURRENT) => {
                expect_eq!(
                    "duplicate-reply-noop",
                    got3,
                    (CURRENT, psel.as_deref(), None::<&str>)
                );
                expect_eq!("duplicate-generation", resp.generation, pg);
            }
            (Action::Accept, WAITING) => expect_eq!("accept-defers", got, (WAITING, None::<&str>)),
            (Action::Accept, CURRENT) => expect_eq!("accept-selected", got, (want_state, want)),
            (Action::Hotkey, HIDDEN) => {
                expect_eq!("hotkey-show", got3, (WAITING, None::<&str>, None::<&str>))
            }
            (Action::Edit(_), WAITING | CURRENT) => {
                expect_eq!("edit-waiting", got, (WAITING, None::<&str>))
            }
            (Action::Hotkey, WAITING | CURRENT) => {
                expect_eq!("hotkey-hides", resp.state.as_str(), HIDDEN)
            }
            (Action::Refresh, CURRENT) => {
                expect_eq!(
                    "refresh-retains",
                    got3,
                    (CURRENT, psel.as_deref(), None::<&str>)
                );
                expect_eq!("refresh-generation", resp.generation > pg, true);
            }
            (Action::Refresh, WAITING) => {
                expect_eq!(
                    "refresh-waits",
                    got3,
                    (WAITING, psel.as_deref(), None::<&str>)
                );
                expect_eq!("refresh-generation", resp.generation > pg, true);
            }
            (Action::Escape, WAITING | CURRENT) => {
                expect_eq!("escape-hides", got, (HIDDEN, None::<&str>))
            }
            _ => expect_eq!("no-launch", resp.launched.as_deref(), None::<&str>),
        }
        if matches!(action, Action::ReplyCurrent) && ps == WAITING {
            w.state.accept_pending = false;
        }
        if resp.state == HIDDEN {
            w.state.accept_pending = false;
            w.state.query.clear();
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "native-blood"))]
mod props {
    use super::*;
    use tear_pbt::prelude::*;
    const Q: [(&str, usize); 2] = [("term", 3), ("calc", 0)];
    fn t(r: &Response) -> (&str, Option<&str>) {
        (r.state.as_str(), r.launched.as_deref())
    }
    fn t3(r: &Response) -> (&str, Option<&str>, Option<&str>) {
        (
            r.state.as_str(),
            r.selected.as_deref(),
            r.launched.as_deref(),
        )
    }

    #[tear_pbt::test]
    fn blood_reordered_replies() {
        property(gens::usize_range(0..=15usize), |_cx, bits| {
            let (first, intervening, old_first) = (bits & 1, bits >> 1 & 1, bits & 4 != 0);
            let (q1, _) = Q[first];
            let (q2, si) = Q[1 - first];
            let second = format!("/Applications/{}.app", STEMS[si]);
            let mut d = Driver::open().expect("open driver");
            let show = d.apply(&Action::Hotkey).expect("hotkey");
            let e1 = d.apply(&Action::Edit(q1.into())).expect("edit first");
            assert_eq!(t(&e1), (WAITING, None));
            if intervening == 0 {
                assert_eq!(d.apply(&Action::Escape).expect("escape").state, HIDDEN);
                let blank = |r: &Response| assert_eq!(t3(r), (HIDDEN, None, None));
                blank(&d.apply(&Action::Accept).expect("hidden accept"));
                blank(&d.send("reply", "", e1.generation).expect("queued"));
                blank(&d.send("reply", "", show.generation).expect("older"));
                return;
            }
            let e2 = d.apply(&Action::Edit(q2.into())).expect("edit second");
            assert_eq!(t(&e2), (WAITING, None));
            let fast = d.apply(&Action::Accept).expect("fast accept");
            assert_eq!(t(&fast), (WAITING, None));
            let launched = |r: &Response| assert_eq!(t3(r), (HIDDEN, None, Some(second.as_str())));
            if old_first {
                let stale = d.send("reply", "", e1.generation).expect("old reply");
                assert_eq!(t3(&stale), (WAITING, e2.selected.as_deref(), None));
                assert_eq!(stale.generation, e2.generation);
                launched(&d.send("reply", "", e2.generation).expect("new reply"));
            } else {
                launched(&d.send("reply", "", e2.generation).expect("new reply"));
                let stale = d.send("reply", "", e1.generation).expect("old reply");
                assert_eq!(t3(&stale), (HIDDEN, None, None));
            }
        })
        .runs(32)
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }

    #[tear_pbt::test]
    fn launcher_origin_placement() {
        let rect = gens::tuple((
            gens::constant_from([-512.5, -100.25, 0.0, 80.5, 720.25]),
            gens::constant_from([-20.75, 0.0, 80.5, 300.25]),
            gens::constant_from([1728.0, 719.75, 720.0, 720.25, 1440.0]),
            gens::constant_from([1084.0, 559.75, 560.0, 560.25, 900.0]),
        ));
        property(rect, |_cx, (x, y, w, h)| {
            const EPS: f32 = 0.01;
            let mut d = Driver::open().expect("open driver");
            for macos in [true, false] {
                let req = serde_json::json!({"event": "launcher-origin", "x": x, "y": y, "w": w, "h": h, "macos": macos});
                let [ox, oy]: [f32; 2] = d.request(req).expect("launcher-origin");
                if w > 720.0 {
                    let (left, right) = (ox - x, x + w - ox - 720.0);
                    assert!(left >= -EPS && right >= -EPS, "side gaps nonnegative: {left} {right}");
                    assert!((left - right).abs() <= EPS, "centered x: {left} vs {right}");
                } else {
                    assert_eq!(ox, x, "undersize x fallback");
                }
                if !macos || h <= 560.0 {
                    assert_eq!(oy, y, "non-macOS/undersize y fallback");
                } else {
                    let (above, below) = (y + h - oy - 560.0, oy - y);
                    assert!(above >= -EPS && below >= -EPS, "vertical gaps nonnegative: {above} {below}");
                    assert!((below - 2.0 * above).abs() <= EPS, "below twice above: {below} vs {above}");
                }
            }
        })
        .slow_case_ms(Some(10_000))
        .total_generation_timeout_ms(Some(120_000))
        .check();
    }
}

#[cfg(test)]
mod actions;
#[cfg(test)]
mod bindings;
#[cfg(test)]
mod calendar;
#[cfg(test)]
mod celebration;
#[cfg(test)]
mod desktops;
#[cfg(test)]
mod devtools;
#[cfg(test)]
mod emoji;
#[cfg(test)]
mod github;
#[cfg(test)]
mod history;
#[cfg(test)]
mod history_store;
#[cfg(test)]
mod inline;
#[cfg(test)]
mod navigation;
#[cfg(test)]
mod preferences;
#[cfg(test)]
mod processes;
#[cfg(test)]
mod providers;
#[cfg(test)]
mod quicklinks;
#[cfg(test)]
mod rank;
#[cfg(test)]
mod registry;
#[cfg(test)]
mod scripts;
#[cfg(test)]
mod settings;
#[cfg(test)]
mod updates;
