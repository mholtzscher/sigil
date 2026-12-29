//! Appearance gallery vs the real Preferences: focus never writes,
//! activation applies only after a committed completion, pending edits
//! refuse activation, and failures/stale/reloads converge on the last
//! commit. Completions arrive at `appearance_saved`; the rest is Rune events.
use super::*;
use crate::theme::{Appearance, ThemeId};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use tear_pbt::prelude::*;

#[derive(Clone, Copy, Debug)]
enum Action {
    Focus(ThemeId),
    Arrow(u8),
    Enter,
    Space,
    EscapeKey,
    ClickTheme(ThemeId),
    ClickIcons(Option<ThemeId>),
    ClickReset,
    CmdEnter,
    SetNotice,
    TabInto,
    TabOut,
    BeginPending(store::AppearanceEdit),
    CompleteOk(bool),
    CompleteErr,
    CompleteStale,
    Reload(Appearance),
    CloseReopen,
}
use Action::*;

const ARCANE: Appearance = Appearance {
    theme: ThemeId::Arcane,
    icon_set: None,
};

fn frame(rt: &mut Runtime<Preferences>) {
    rt.frame(0.02);
}

fn config_for(a: Appearance) -> (Config, toml::Table) {
    let mut text = format!("[appearance]\ntheme = '{}'\n", a.theme.slug());
    if let Some(icon) = a.icon_set {
        text += &format!("icon_set = '{}'\n", icon.slug());
    }
    let config = Config::parse(&text);
    assert_eq!(config.appearance, a, "fixture parse");
    (config, toml::from_str(&text).unwrap())
}

fn appearance_gen() -> Gen<Appearance> {
    gens::tuple((
        gens::constant_from(ThemeId::ALL),
        gens::bool(),
        gens::constant_from(ThemeId::ALL),
    ))
    .map(|(t, pin, i)| Appearance {
        theme: t,
        icon_set: pin.then_some(i),
    })
}

fn open_gallery(initial: Appearance, size: (f32, f32)) -> Runtime<Preferences> {
    let (config, raw) = config_for(initial);
    let mut rt = app().headless_runtime(size, Env::new(true, 1.));
    rt.state = Preferences::new(vec![], &config, &raw);
    frame(&mut rt);
    rt.click("page-appearance");
    frame(&mut rt);
    rt
}

fn tile_key(id: ThemeId) -> String {
    format!("appearance-theme-{}", id.slug())
}

fn icons_key(choice: Option<ThemeId>) -> String {
    match choice {
        Some(id) => format!("appearance-icons-{}", id.slug()),
        None => "appearance-icons-match".into(),
    }
}

/// (accessible name, rect) of a tile from the live tree.
fn tile(rt: &Runtime<Preferences>, id: ThemeId) -> (String, [f32; 4]) {
    let key = tile_key(id);
    let els = rt.elements();
    let el = els
        .iter()
        .find(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.ends_with(&key)))
        .unwrap_or_else(|| panic!("gallery-tile-present {key}"));
    (el.accessible_name.clone().unwrap_or_default(), el.rect)
}

fn in_view(rt: &Runtime<Preferences>, r: [f32; 4]) -> bool {
    let (vw, vh) = rt.viewport();
    r[0] < vw && r[0] + r[2] > 0. && r[1] < vh && r[1] + r[3] > 0.
}

fn assert_focused(rt: &mut Runtime<Preferences>, id: ThemeId, visible: bool) {
    if visible {
        for _ in 0..40 {
            rt.frame(0.02);
            if in_view(rt, tile(rt, id).1) {
                break;
            }
        }
    }
    let key = tile_key(id);
    let els = rt.elements();
    assert!(
        els.iter().any(|e| !e.exiting
            && e.focused
            && e.key.as_deref().is_some_and(|k| k.ends_with(&key))),
        "gallery-focus-key {key}"
    );
    if visible {
        let r = tile(rt, id).1;
        assert!(in_view(rt, r), "gallery-focused-tile-in-view {r:?}");
    }
}

/// Hand-checked adjacency/boundary moves on the two-column gallery
/// (catalogue order): (from, dir, to), dir as in `dir_key`. Expected
/// landings are independent of production navigate math.
const MOVES: [(ThemeId, u8, ThemeId); 12] = [
    (ThemeId::CutGlass, 0, ThemeId::Sigils),
    (ThemeId::Sigils, 0, ThemeId::Miniatures),
    (ThemeId::Miniatures, 0, ThemeId::Graphite),
    (ThemeId::Graphite, 2, ThemeId::Industrial),
    (ThemeId::CutGlass, 2, ThemeId::Miniatures),
    (ThemeId::Sigils, 1, ThemeId::CutGlass),
    (ThemeId::CutGlass, 1, ThemeId::Classic),
    (ThemeId::Classic, 0, ThemeId::CutGlass),
    (ThemeId::Swiss, 4, ThemeId::CutGlass),
    (ThemeId::Swiss, 5, ThemeId::Classic),
    (ThemeId::Sigils, 3, ThemeId::Classic),
    (ThemeId::Origami, 2, ThemeId::Classic),
];

fn dir_key(dir: u8) -> Key {
    match dir {
        0 => Key::Right,
        1 => Key::Left,
        2 => Key::Down,
        3 => Key::Up,
        4 => Key::Home,
        _ => Key::End,
    }
}

/// Sends Escape; returns the theme gallery-focus held before the key.
fn escape_theme(rt: &mut Runtime<Preferences>) -> Option<ThemeId> {
    let base = match rt.state.gallery_focus {
        Some(appearance::GalleryFocus::Theme(id)) => Some(id),
        _ => None,
    };
    rt.key(Key::Escape.into());
    frame(rt);
    base
}

/// Spec-level edit effect on a snapshot: only the named field changes
/// (Reset restores the default); the other field is retained.
fn apply_edit(a: &mut Appearance, edit: store::AppearanceEdit) {
    match edit {
        store::AppearanceEdit::Theme(theme) => a.theme = theme,
        store::AppearanceEdit::Icons(icon_set) => a.icon_set = icon_set,
        store::AppearanceEdit::Reset => *a = Appearance::default(),
    }
}

type Pending = (Index, Revision, Appearance);

/// Last committed snapshot plus what the rows should show. Rows lag the
/// applied snapshot only while a reload lands during a pending write.
struct Model {
    applied: Appearance,
    rows: Appearance,
    pending: Option<Pending>,
    retired: Vec<(Index, Revision)>,
    errors: [Option<String>; 2],
    broken: Option<String>,
    notice: Option<String>,
}

impl Model {
    fn new(applied: Appearance) -> Self {
        Self {
            applied,
            rows: applied,
            pending: None,
            retired: vec![],
            errors: [None, None],
            broken: None,
            notice: None,
        }
    }

    /// Synchronous activation outcome (native=None): applies iff idle.
    fn synced(&mut self, edit: store::AppearanceEdit) {
        if self.pending.is_none() {
            apply_edit(&mut self.applied, edit);
            self.rows = self.applied;
            self.errors = [None, None];
            self.broken = None;
        }
    }

    fn clicked(&mut self, rt: &mut Runtime<Preferences>, key: &str, edit: store::AppearanceEdit) {
        rt.click(key);
        frame(rt);
        self.synced(edit);
    }

    fn reloaded(&mut self, rt: &mut Runtime<Preferences>, next: Appearance) {
        let busy = self.pending.is_some();
        let (config, raw) = config_for(next);
        let snapshot = rt.state.reload_snapshot();
        rt.update(move |s, _| s.merge_reload(snapshot, &config, &raw));
        frame(rt);
        self.applied = next;
        if !busy {
            self.rows = next;
            self.errors = [None, None];
            self.broken = None;
        }
    }

    /// Starts a simulated async write; false when one is already pending.
    fn begin(&mut self, rt: &mut Runtime<Preferences>, edit: store::AppearanceEdit) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let mut candidate = self.applied;
        apply_edit(&mut candidate, edit);
        let mut slot = None;
        rt.update(|s, _| {
            s.appearance_pending = Some(candidate);
            let index = match edit {
                store::AppearanceEdit::Icons(_) => s.index("appearance", "icon_set"),
                _ => s.index("appearance", "theme"),
            };
            slot = Some((index, s.begin_save(index)));
        });
        let (index, revision) = slot.unwrap();
        self.errors[index.1] = None;
        self.pending = Some((index, revision, candidate));
        frame(rt);
        true
    }

    /// Delivers a worker completion: mode 0 = Ok(candidate, warn),
    /// 1 = Err, 2 = stale Ok for a retired (index, revision).
    fn deliver(&mut self, rt: &mut Runtime<Preferences>, mode: u8, warn: bool) -> bool {
        let stale = Appearance {
            theme: ThemeId::Classic,
            icon_set: Some(ThemeId::Classic),
        };
        let (index, revision, result, warning) = match mode {
            2 => {
                let Some(pair) = self.retired.last().copied() else {
                    return false;
                };
                (pair.0, pair.1, Ok(stale), None)
            }
            1 => {
                let Some((index, revision, _)) = self.pending.take() else {
                    return false;
                };
                (index, revision, Err("Save failed".into()), None)
            }
            _ => {
                let Some((index, revision, candidate)) = self.pending.take() else {
                    return false;
                };
                (
                    index,
                    revision,
                    Ok(candidate),
                    warn.then_some("Bogus sibling ignored".to_string()),
                )
            }
        };
        let warn2 = warning.clone();
        let value = result.clone();
        rt.update(move |s, _| s.appearance_saved(index, revision, value, warn2));
        frame(rt);
        if mode != 2 {
            self.retired.push((index, revision));
        }
        match result {
            Ok(value) if mode == 0 => {
                self.applied = value;
                self.rows = value;
                self.errors = [None, None];
                self.broken = warning;
            }
            Err(_) => {
                // Failed save resyncs rows to the current applied value
                // (which may have moved via a reload during the write) and
                // clears dirty drafts; the row error shows and any
                // unrelated notice is preserved.
                self.rows = self.applied;
                self.errors[index.1] = Some("Save failed".into());
            }
            _ => {}
        }
        true
    }

    fn check(&self, s: &Preferences) {
        assert_eq!(s.appearance, self.applied, "gallery-applied-is-last-commit");
        let page = &s.pages[s.page_index("appearance")];
        assert_eq!(
            page.rows[0].value,
            V::String(self.rows.theme.slug().into()),
            "gallery-theme-row"
        );
        let icons = self
            .rows
            .icon_set
            .map(|i| i.slug().to_string())
            .unwrap_or_default();
        assert_eq!(page.rows[1].value, V::String(icons), "gallery-icons-row");
        assert_eq!(&page.broken, &self.broken, "gallery-broken-banner");
        assert_eq!(&s.notice, &self.notice, "gallery-notice");
        for (row, error) in page.rows.iter().zip(&self.errors) {
            assert_eq!(&row.error, error, "gallery-row-error");
        }
        match &self.pending {
            Some((index, revision, candidate)) => {
                assert_eq!(
                    page.rows[index.1].pending,
                    Some(revision.input),
                    "gallery-pending-marker"
                );
                assert_eq!(
                    s.appearance_pending,
                    Some(*candidate),
                    "gallery-pending-candidate"
                );
            }
            None => {
                assert!(
                    page.rows.iter().all(|r| r.pending.is_none()),
                    "gallery-no-pending-row"
                );
                assert_eq!(s.appearance_pending, None, "gallery-no-pending-candidate");
            }
        }
    }
}

#[tear_pbt::test(runs = 8)]
fn appearance_gallery_sequences_converge_on_last_commit() {
    let theme = gens::constant_from(ThemeId::ALL);
    let edits = gens::constant_from([
        store::AppearanceEdit::Theme(ThemeId::CutGlass),
        store::AppearanceEdit::Theme(ThemeId::Swiss),
        store::AppearanceEdit::Icons(Some(ThemeId::Mon)),
        store::AppearanceEdit::Icons(None),
        store::AppearanceEdit::Reset,
    ]);
    let action = gens::one_of([
        theme.clone().map(Focus),
        theme.clone().map(ClickTheme),
        gens::tuple((gens::bool(), theme.clone())).map(|(pin, id)| ClickIcons(pin.then_some(id))),
        gens::usize_range(0..=MOVES.len() - 1).map(|i| Arrow(i as u8)),
        gens::constant_from([Enter, Space, EscapeKey, ClickReset, SetNotice]),
        gens::constant_from([
            CmdEnter,
            CompleteErr,
            CompleteStale,
            CloseReopen,
            TabInto,
            TabOut,
        ]),
        edits.map(BeginPending),
        gens::bool().map(CompleteOk),
        appearance_gen().map(Reload),
    ]);
    let _ = property(
        (appearance_gen(), gens::vec(action, 1..=14)),
        |cx, (initial, steps)| {
            let mut rt = open_gallery(initial, (850., 2600.));
            let mut m = Model::new(initial);
            m.check(&rt.state);
            for step in steps {
                match step {
                    Focus(id) => {
                        rt.focus_by_role("button", &tile(&rt, id).0);
                        frame(&mut rt);
                        assert_eq!(rt.state.preview, Some(id), "gallery-focus-previews-only");
                    }
                    Arrow(case) => {
                        let (from, dir, expected) = MOVES[case as usize];
                        if rt.state.gallery_focus != Some(appearance::GalleryFocus::Theme(from)) {
                            continue;
                        }
                        rt.key(dir_key(dir).into());
                        frame(&mut rt);
                        assert_eq!(rt.state.preview, Some(expected), "gallery-arrow-preview");
                        assert_focused(&mut rt, expected, false);
                    }
                    EscapeKey => {
                        if let Some(id) = escape_theme(&mut rt)
                            && id != m.applied.theme
                        {
                            assert_eq!(
                                rt.state.preview,
                                Some(m.applied.theme),
                                "gallery-escape-to-applied"
                            );
                        }
                    }
                    Enter | Space => {
                        let Some(focused) = rt.state.gallery_focus else {
                            continue;
                        };
                        let edit = match focused {
                            appearance::GalleryFocus::Theme(id) => store::AppearanceEdit::Theme(id),
                            appearance::GalleryFocus::Icons(c) => store::AppearanceEdit::Icons(c),
                            appearance::GalleryFocus::Reset => store::AppearanceEdit::Reset,
                        };
                        match step {
                            Enter => rt.key(Key::Enter.into()),
                            _ => rt.key(Key::Text(" ".into()).into()),
                        }
                        frame(&mut rt);
                        m.synced(edit);
                    }
                    ClickTheme(id) => {
                        rt.click(&tile_key(id));
                        frame(&mut rt);
                        assert_eq!(rt.state.preview, Some(id), "gallery-click-previews");
                        assert_focused(&mut rt, id, false);
                        m.synced(store::AppearanceEdit::Theme(id));
                    }
                    ClickIcons(choice) => {
                        m.clicked(
                            &mut rt,
                            &icons_key(choice),
                            store::AppearanceEdit::Icons(choice),
                        );
                    }
                    SetNotice => {
                        rt.update(|s, _| s.notice = Some("other notice".into()));
                        frame(&mut rt);
                        m.notice = Some("other notice".into());
                    }
                    CmdEnter => {
                        cx.collect("cmd-enter");
                        rt.key(KeyEvent {
                            key: Key::Enter,
                            mods: Mods::CMD,
                        });
                        frame(&mut rt);
                    }
                    TabInto => {
                        cx.collect("tab-into");
                        // Focus (do not click) the Appearance nav entry:
                        // activating it would select() and dismiss notices.
                        rt.focus_by_role("button", "Appearance");
                        let first = ThemeId::ALL[0];
                        for _ in 0..20 {
                            rt.key(Key::Tab.into());
                            frame(&mut rt);
                            if rt.state.gallery_focus
                                == Some(appearance::GalleryFocus::Theme(first))
                            {
                                break;
                            }
                        }
                        assert_eq!(
                            rt.state.gallery_focus,
                            Some(appearance::GalleryFocus::Theme(first)),
                            "gallery-tab-into-gallery"
                        );
                        assert_eq!(rt.state.preview, Some(first), "gallery-tab-into-preview");
                        assert_focused(&mut rt, first, false);
                    }
                    TabOut => {
                        if rt.state.gallery_focus
                            != Some(appearance::GalleryFocus::Theme(ThemeId::Classic))
                        {
                            continue;
                        }
                        cx.collect("tab-out");
                        rt.key(Key::Tab.into());
                        frame(&mut rt);
                        assert_eq!(
                            rt.state.gallery_focus,
                            Some(appearance::GalleryFocus::Icons(None)),
                            "gallery-tab-out-to-icons"
                        );
                        assert_eq!(rt.state.preview, None, "gallery-tab-out-clears-preview");
                    }
                    ClickReset => {
                        m.clicked(&mut rt, "appearance-reset", store::AppearanceEdit::Reset);
                    }
                    BeginPending(edit) => {
                        if m.begin(&mut rt, edit) {
                            cx.collect("pending");
                        }
                    }
                    CompleteOk(warn) => {
                        if m.deliver(&mut rt, 0, warn) {
                            cx.collect("complete-ok");
                        }
                    }
                    CompleteErr => {
                        if m.deliver(&mut rt, 1, false) {
                            cx.collect("complete-err");
                        }
                    }
                    CompleteStale => {
                        if m.deliver(&mut rt, 2, false) {
                            cx.collect("stale");
                        }
                    }
                    Reload(next) => {
                        cx.collect("reload");
                        m.reloaded(&mut rt, next);
                    }
                    CloseReopen => {
                        // A closed headless runtime permanently ignores
                        // request_close, so close this live one, verify it
                        // closed and blurred, then swap the retained
                        // Preferences state into a fresh runtime (as the
                        // native window retains state across reopen).
                        rt.request_close();
                        frame(&mut rt);
                        assert!(rt.window_closed(), "gallery-close-actually-closed");
                        assert_eq!(rt.state.preview, None, "gallery-close-clears-preview");
                        assert!(
                            !rt.elements().iter().any(|e| e.focused
                                && e.key
                                    .as_deref()
                                    .is_some_and(|k| k.contains("appearance-theme-"))),
                            "gallery-close-blurs-tile"
                        );
                        let mut fresh = app().headless_runtime((850., 2600.), Env::new(true, 1.));
                        std::mem::swap(&mut fresh.state, &mut rt.state);
                        rt = fresh;
                        frame(&mut rt);
                        let applied = m.applied;
                        m.reloaded(&mut rt, applied);
                    }
                }
                m.check(&rt.state);
            }
        },
    )
    // Regression: toggling the broken banner must not lose tile focus
    // after a click (stable body keys in ui.rs).
    .example((
        Appearance {
            theme: ThemeId::CutGlass,
            icon_set: None,
        },
        vec![
            BeginPending(store::AppearanceEdit::Theme(ThemeId::CutGlass)),
            CompleteOk(true),
            ClickTheme(ThemeId::CutGlass),
        ],
    ))
    .example((ARCANE, vec![SetNotice, TabInto]))
    .example((
        ARCANE,
        vec![
            Focus(ThemeId::CutGlass),
            CloseReopen,
            Focus(ThemeId::CutGlass),
            CloseReopen,
        ],
    ))
    .example((
        ARCANE,
        vec![Focus(ThemeId::CutGlass), CmdEnter, Arrow(0), Enter],
    ))
    // Regression: a failed save after a pending-period reload resyncs
    // rows to the reloaded applied value; the next reload clears the row
    // error (the resync already cleared dirty), but the notice survives.
    .example((
        ARCANE,
        vec![
            SetNotice,
            BeginPending(store::AppearanceEdit::Theme(ThemeId::Swiss)),
            Reload(Appearance {
                theme: ThemeId::Mon,
                icon_set: Some(ThemeId::Swiss),
            }),
            CompleteErr,
            Reload(Appearance {
                theme: ThemeId::Mon,
                icon_set: Some(ThemeId::Swiss),
            }),
        ],
    ))
    .example((
        ARCANE,
        vec![
            ClickTheme(ThemeId::Swiss),
            BeginPending(store::AppearanceEdit::Icons(Some(ThemeId::Mon))),
            ClickTheme(ThemeId::Origami),
            CompleteErr,
            ClickIcons(None),
        ],
    ))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

/// At minimum size, keyboard movement must scroll the focused tile into
/// view and Enter/Space must apply it. Focus movement alone never writes.
#[tear_pbt::test(runs = 6)]
fn appearance_gallery_focus_scrolls_and_activates_at_minimum_size() {
    let action = gens::one_of([
        gens::usize_range(0..=MOVES.len() - 1).map(|i| Arrow(i as u8)),
        gens::constant_from([Enter, Space, EscapeKey]),
    ]);
    let _ = property(
        (appearance_gen(), gens::vec(action, 1..=10)),
        |cx, (initial, steps)| {
            let mut rt = open_gallery(initial, (760., 510.));
            let first = ThemeId::ALL[0];
            rt.focus_by_role("button", &tile(&rt, first).0);
            frame(&mut rt);
            assert_eq!(rt.state.preview, Some(first), "gallery-min-initial-focus");
            let mut m = Model::new(initial);
            for step in steps {
                match step {
                    Arrow(case) => {
                        let (from, dir, expected) = MOVES[case as usize];
                        if rt.state.gallery_focus != Some(appearance::GalleryFocus::Theme(from)) {
                            continue;
                        }
                        cx.collect("min-arrow");
                        rt.key(dir_key(dir).into());
                        assert_focused(&mut rt, expected, true);
                        assert_eq!(
                            rt.state.preview,
                            Some(expected),
                            "gallery-min-arrow-preview"
                        );
                    }
                    EscapeKey => {
                        let base = escape_theme(&mut rt);
                        if let Some(id) = base
                            && id != m.applied.theme
                        {
                            assert_focused(&mut rt, m.applied.theme, true);
                            assert_eq!(
                                rt.state.preview,
                                Some(m.applied.theme),
                                "gallery-min-escape-to-applied"
                            );
                        }
                    }
                    Enter | Space => {
                        let Some(appearance::GalleryFocus::Theme(id)) = rt.state.gallery_focus
                        else {
                            continue;
                        };
                        match step {
                            Enter => rt.key(Key::Enter.into()),
                            _ => rt.key(Key::Text(" ".into()).into()),
                        }
                        frame(&mut rt);
                        m.synced(store::AppearanceEdit::Theme(id));
                        assert_eq!(
                            rt.state.preview,
                            Some(id),
                            "gallery-min-activate-keeps-preview"
                        );
                        assert_focused(&mut rt, id, true);
                    }
                    _ => continue,
                }
                m.check(&rt.state);
            }
        },
    )
    .example((ARCANE, vec![Arrow(0), Arrow(1), Arrow(2), Arrow(3), Enter]))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
