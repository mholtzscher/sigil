//! Appearance gallery: miniature previews built with the real theme and
//! symbol renderers, keyboard navigation, and the save/sync completion hooks.
use super::*;
use crate::theme::{Appearance, Theme, ThemeId};
use rune::{Color, El, Key, KeyEvent, TextStyle, col, el, row, spacer, text};
use rune_kit::Kit;

const COLUMNS: usize = 2;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GalleryFocus {
    Theme(ThemeId),
    Icons(Option<ThemeId>),
    Reset,
}

fn icon_choices() -> Vec<Option<ThemeId>> {
    std::iter::once(None)
        .chain(ThemeId::ALL.iter().map(|id| Some(*id)))
        .collect()
}

pub(super) fn schema(appearance: Appearance) -> SettingsSchema {
    let theme_options: Vec<(String, String)> = ThemeId::ALL
        .iter()
        .map(|id| (id.slug().into(), id.theme().name.into()))
        .collect();
    let mut icon_options = vec![(String::new(), "Match theme".to_string())];
    icon_options.extend(
        ThemeId::ALL
            .iter()
            .map(|id| (id.slug().into(), id.theme().name.into())),
    );
    SettingsSchema {
        fields: vec![
            SettingField {
                key: "theme".into(),
                label: "Theme".into(),
                help: "Preview a theme, then press Enter to apply it.".into(),
                kind: K::Choice(theme_options),
                default: V::String(appearance.theme.slug().into()),
            },
            SettingField {
                key: "icon_set".into(),
                label: "Icons".into(),
                help: String::new(),
                kind: K::Choice(icon_options),
                default: V::String(
                    appearance
                        .icon_set
                        .map(|id| id.slug().to_string())
                        .unwrap_or_default(),
                ),
            },
        ],
    }
}

fn tile_key(id: ThemeId) -> String {
    format!("appearance-theme-{}", id.slug())
}
fn icons_key(id: Option<ThemeId>) -> String {
    match id {
        Some(id) => format!("appearance-icons-{}", id.slug()),
        None => "appearance-icons-match".into(),
    }
}

fn label_text(s: &str, size: f32, weight: f32, color: u32) -> El {
    text(s.to_owned())
        .font(TextStyle::new(size, weight))
        .color(Color::srgb(color))
        .truncate_fade()
}
fn plain(s: &str, size: f32, weight: f32, color: u32) -> El {
    text(s.to_owned())
        .font(TextStyle::new(size, weight))
        .color(Color::srgb(color))
}

fn symbol(s: &Preferences, set: ThemeId, name: &'static str) -> El {
    s.symbols
        .tile(&s.icons, set, name, s.native.is_none())
        .unwrap_or_else(|| el().size(28., 28.))
}

fn gallery_icon(
    s: &Preferences,
    theme: &Theme,
    set: ThemeId,
    name: &'static str,
    selected: bool,
) -> El {
    theme.selected_icon(symbol(s, set, name), selected, 28.)
}

fn mini_row(
    s: &Preferences,
    theme: &Theme,
    icon: &'static str,
    title: &str,
    right: Option<El>,
    selected: bool,
) -> El {
    let c = &theme.colors;
    let glyph = gallery_icon(
        s,
        theme,
        s.appearance.icon_set.unwrap_or(theme.id),
        icon,
        selected,
    );
    let fg = if selected {
        c.on_selection
    } else {
        c.text_strong
    };
    let mut body = row()
        .w_full()
        .h(28.)
        .px(6.)
        .gap(6.)
        .center_y()
        .child(glyph)
        .child(
            label_text(title, 12., if selected { 600. } else { 400. }, fg)
                .grow(1.)
                .min_w(0.),
        );
    if let Some(right) = right {
        body = body.child(right);
    }
    if selected {
        theme.selected(body)
    } else {
        body.radius(theme.row_radius)
    }
}

fn miniature(s: &Preferences, theme: &Theme) -> El {
    let c = &theme.colors;
    let header = row()
        .w_full()
        .h(28.)
        .px(8.)
        .gap(6.)
        .center_y()
        .radius(theme.window_radius.min(8.))
        .fill(Color::srgb(c.header))
        .child(
            label_text("Search\u{2026}", 12., 400., c.placeholder)
                .grow(1.)
                .min_w(0.),
        )
        .child(theme.keycap("Esc", false));
    let header = theme.paint_header(header);
    let footer = row()
        .w_full()
        .h(22.)
        .px(8.)
        .gap(6.)
        .center_y()
        .child(spacer())
        .child(plain("Open", 10., 400., c.text_muted))
        .child(theme.keycap("Enter", true));
    let footer = theme.paint_footer(footer);
    let panel = col()
        .w_full()
        .gap(3.)
        .px(5.)
        .py(5.)
        .radius(theme.window_radius)
        .border(1., Color::srgb(c.border))
        .child(header)
        .child(mini_row(
            s,
            theme,
            "calendar",
            "Calendar",
            Some(plain("In 10 min", 11., 400., c.accent_text)),
            false,
        ))
        .child(mini_row(
            s,
            theme,
            "clipboard",
            "Clipboard",
            Some(theme.keycap("\u{2325}V", theme.id == ThemeId::Classic)),
            true,
        ))
        .child(mini_row(s, theme, "link", "Quicklinks", None, false))
        .child(mini_row(s, theme, "devtools", "JSON", None, false))
        .child(footer);
    theme.paint_window(panel)
}

fn badge(s: &Preferences, label: &str) -> El {
    let c = &s.appearance.theme.theme().colors;
    row()
        .h(20.)
        .px(7.)
        .center_y()
        .radius(10.)
        .fill(Color::srgb(c.accent))
        .child(plain(label, 10., 600., c.on_accent))
}

fn theme_tile(s: &Preferences, id: ThemeId, number: usize) -> El {
    let theme = id.theme();
    let c = &s.appearance.theme.theme().colors;
    let applied = s.appearance.theme == id;
    let focused = s.preview == Some(id);
    let saving = s.appearance_pending.is_some_and(|a| a.theme == id)
        && s.pages[s.page_index("appearance")].rows[0]
            .pending
            .is_some();
    let mut name_row = row()
        .w_full()
        .gap(6.)
        .center_y()
        .child(label_text(
            &format!("{:02}", number + 1),
            11.,
            600.,
            c.accent_text,
        ))
        .child(
            label_text(theme.name, 13., 600., c.text_strong)
                .grow(1.)
                .min_w(0.),
        );
    if saving {
        name_row = name_row.child(badge(s, "Saving\u{2026}"));
    } else if applied {
        name_row = name_row.child(badge(s, "Applied"));
    }
    let mut label = format!("{} theme", theme.name);
    if applied {
        label.push_str(", applied");
    }
    if saving {
        label.push_str(", saving");
    }
    if focused {
        label.push_str(", focused");
    }
    let border_width = if focused { 2. } else { 1. };
    let border_color = if focused { c.accent } else { c.border };
    col()
        .key(tile_key(id))
        .role("button")
        .label(label)
        .checked(applied)
        .focusable(true)
        .on_focus_change(move |s: &mut Preferences, focused, _| {
            if focused {
                s.preview = Some(id);
                s.gallery_focus = Some(GalleryFocus::Theme(id));
            } else {
                if s.preview == Some(id) {
                    s.preview = None;
                }
                if s.gallery_focus == Some(GalleryFocus::Theme(id)) {
                    s.gallery_focus = None;
                }
            }
        })
        .on_press(move |s: &mut Preferences, _tx: &mut Tx| {
            s.preview = Some(id);
            s.gallery_focus = Some(GalleryFocus::Theme(id));
            s.choose_appearance(store::AppearanceEdit::Theme(id));
        })
        .grow(1.)
        .min_w(0.)
        .px(10.)
        .py(10.)
        .gap(8.)
        .radius(theme.window_radius.clamp(0., 18.))
        .fill(Color::srgb(c.surface))
        .border(border_width, Color::srgb(border_color))
        .child(name_row)
        .child(miniature(s, theme))
}

fn icon_choice(s: &Preferences, choice: Option<ThemeId>, title: String) -> El {
    let theme = s.appearance.theme.theme();
    let c = &theme.colors;
    let active = s.appearance.icon_set == choice;
    let saving = s.appearance_pending.is_some_and(|a| a.icon_set == choice)
        && s.pages[s.page_index("appearance")].rows[1]
            .pending
            .is_some();
    let set = choice.unwrap_or(s.appearance.theme);
    let mut label = format!("{title} icons");
    if active {
        label.push_str(", applied");
    }
    if saving {
        label.push_str(", saving");
    }
    let mut body = row()
        .w_full()
        .h(40.)
        .px(9.)
        .gap(9.)
        .center_y()
        .child(gallery_icon(
            s,
            s.appearance.theme.theme(),
            set,
            "clipboard",
            active,
        ))
        .child(
            label_text(
                &title,
                12.,
                600.,
                if active {
                    c.on_selection
                } else {
                    c.text_strong
                },
            )
            .grow(1.)
            .min_w(0.),
        );
    if saving {
        body = body.child(badge(s, "Saving\u{2026}"));
    } else if active {
        body = body.child(badge(s, "Applied"));
    }
    let body = if active {
        body.radius(9.)
            .fill(Color::srgb(c.selection))
            .border(1., Color::srgb(c.accent))
    } else {
        body.radius(9.)
            .fill(Color::srgb(c.field))
            .border(1., Color::srgb(c.border))
    };
    body.key(icons_key(choice))
        .role("button")
        .label(label)
        .checked(active)
        .focusable(true)
        .on_focus_change(move |s: &mut Preferences, focused, _| {
            if focused {
                s.gallery_focus = Some(GalleryFocus::Icons(choice));
            } else if s.gallery_focus == Some(GalleryFocus::Icons(choice)) {
                s.gallery_focus = None;
            }
        })
        .on_press(move |s: &mut Preferences, _tx: &mut Tx| {
            s.gallery_focus = Some(GalleryFocus::Icons(choice));
            s.choose_appearance(store::AppearanceEdit::Icons(choice));
        })
}

pub(super) fn view(s: &Preferences, _k: &Kit) -> El {
    let theme = s.appearance.theme.theme();
    let c = &theme.colors;
    let page = &s.pages[s.page_index("appearance")];
    let pending = page.rows.iter().any(|r| r.pending.is_some());
    let mut gallery = col().w_full().gap(12.);
    for chunk in ThemeId::ALL.chunks(COLUMNS) {
        let mut tiles = row().w_full().gap(12.);
        for id in chunk {
            let number = ThemeId::ALL.iter().position(|t| t == id).unwrap();
            tiles = tiles.child(theme_tile(s, *id, number));
        }
        for _ in chunk.len()..COLUMNS {
            tiles = tiles.child(el().grow(1.).min_w(0.));
        }
        gallery = gallery.child(tiles);
    }
    let effective = s.appearance.icons();
    let summary = format!(
        "Current: {}{}",
        s.appearance.theme.theme().name,
        match s.appearance.icon_set {
            Some(_) => format!(" \u{00b7} Icons: {} (pinned)", effective.theme().name),
            None => " \u{00b7} Icons follow theme".to_string(),
        }
    );
    let gallery_section = col()
        .w_full()
        .gap(10.)
        .key("setting-theme")
        .child(
            col()
                .w_full()
                .gap(2.)
                .child(
                    plain(&summary, 13., 600., c.text_strong)
                        .w_full()
                        .wrap_anywhere(),
                )
                .child(plain("Theme", 15., 500., c.text_strong)),
        )
        .child(gallery);
    let gallery_section = match &page.rows[0].error {
        Some(error) => gallery_section.child(super::ui::warning(error, theme)),
        None => gallery_section,
    };
    let effective_note = match s.appearance.icon_set {
        Some(_) => "Pinned icons stay when the theme changes.".to_string(),
        None => "Icons follow the selected theme.".to_string(),
    };
    let mut icons_grid = col().w_full().gap(8.);
    let choices: Vec<(Option<ThemeId>, String)> = icon_choices()
        .into_iter()
        .map(|choice| {
            let title = match choice {
                None => "Match theme".to_string(),
                Some(id) => id.theme().name.to_string(),
            };
            (choice, title)
        })
        .collect();
    for chunk in choices.chunks(COLUMNS) {
        let mut buttons = row().w_full().gap(8.);
        for (choice, title) in chunk {
            buttons = buttons.child(icon_choice(s, *choice, title.clone()).grow(1.).min_w(0.));
        }
        for _ in chunk.len()..COLUMNS {
            buttons = buttons.child(el().grow(1.).min_w(0.));
        }
        icons_grid = icons_grid.child(buttons);
    }
    let icons_section = col()
        .w_full()
        .gap(10.)
        .key("setting-icon_set")
        .child(
            col()
                .w_full()
                .gap(2.)
                .child(plain("Icons", 15., 500., c.text_strong))
                .child(
                    plain(&effective_note, 12., 400., c.text_muted)
                        .w_full()
                        .wrap_anywhere(),
                ),
        )
        .child(icons_grid);
    let icons_section = match &page.rows[1].error {
        Some(error) => icons_section.child(super::ui::warning(error, theme)),
        None => icons_section,
    };
    let reset = row()
        .w_full()
        .gap(12.)
        .center_y()
        .child(
            col()
                .min_w(0.)
                .grow(1.)
                .gap(2.)
                .child(plain("Reset appearance", 15., 500., c.text_strong))
                .child(
                    plain(
                        "Arcane Minimalism, matching icons.",
                        12.,
                        400.,
                        c.text_muted,
                    )
                    .w_full()
                    .wrap_anywhere(),
                ),
        )
        .child(
            row()
                .key("appearance-reset")
                .role("button")
                .label("Reset appearance")
                .focusable(true)
                .on_focus_change(move |s: &mut Preferences, focused, _| {
                    if focused {
                        s.gallery_focus = Some(GalleryFocus::Reset);
                    } else if s.gallery_focus == Some(GalleryFocus::Reset) {
                        s.gallery_focus = None;
                    }
                })
                .on_press(move |s: &mut Preferences, _tx: &mut Tx| {
                    s.gallery_focus = Some(GalleryFocus::Reset);
                    s.choose_appearance(store::AppearanceEdit::Reset);
                })
                .h(32.)
                .px(12.)
                .center_y()
                .radius(8.)
                .fill(Color::srgb(if pending { c.field } else { c.error_surface }))
                .border(1., Color::srgb(c.error_border))
                .child(plain(
                    "Reset appearance",
                    13.,
                    600.,
                    if pending { c.text_muted } else { c.error },
                )),
        );
    col()
        .w_full()
        .gap(18.)
        .child(gallery_section)
        .child(el().w_full().h(1.).fill(Color::srgb(c.divider)))
        .child(icons_section)
        .child(el().w_full().h(1.).fill(Color::srgb(c.divider)))
        .child(reset)
}

fn focus_icons(s: &mut Preferences, tx: &mut Tx, choice: Option<ThemeId>) {
    s.gallery_focus = Some(GalleryFocus::Icons(choice));
    let key = icons_key(choice);
    tx.focus(key.clone(), true);
    tx.scroll_into_view(key);
}

fn navigate<T: Copy + Eq>(key: &Key, choices: &[T], current: T, applied: T) -> Option<T> {
    let i = choices.iter().position(|value| *value == current)?;
    let n = choices.len();
    let next = match key {
        Key::Right => (i + 1) % n,
        Key::Left => (i + n - 1) % n,
        Key::Down => (i + COLUMNS) % n,
        Key::Up => (i + n - COLUMNS) % n,
        Key::Home => 0,
        Key::End => n - 1,
        Key::Escape if applied != current => return Some(applied),
        _ => return None,
    };
    Some(choices[next])
}

// Rune handles Tab traversal. Programmatic focus needs an explicit scroll request.
pub(super) fn gallery_key(s: &mut Preferences, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.pages[s.page].id != "appearance" || s.recording.is_some() || ev.mods != Default::default()
    {
        return false;
    }
    let Some(focus) = s.gallery_focus else {
        return false;
    };
    if ev.key == Key::Enter || matches!(&ev.key, Key::Text(t) if t == " ") {
        s.choose_appearance(match focus {
            GalleryFocus::Theme(id) => store::AppearanceEdit::Theme(id),
            GalleryFocus::Icons(choice) => store::AppearanceEdit::Icons(choice),
            GalleryFocus::Reset => store::AppearanceEdit::Reset,
        });
        return true;
    }
    match focus {
        GalleryFocus::Theme(current) => {
            let Some(id) = navigate(&ev.key, &ThemeId::ALL, current, s.appearance.theme) else {
                return false;
            };
            s.preview = Some(id);
            s.gallery_focus = Some(GalleryFocus::Theme(id));
            let key = tile_key(id);
            tx.focus(key.clone(), true);
            tx.scroll_into_view(key);
        }
        GalleryFocus::Icons(current) => {
            let Some(choice) = navigate(&ev.key, &icon_choices(), current, s.appearance.icon_set)
            else {
                return false;
            };
            focus_icons(s, tx, choice);
        }
        GalleryFocus::Reset => match ev.key {
            Key::Escape | Key::Left | Key::Up => focus_icons(s, tx, s.appearance.icon_set),
            _ => return false,
        },
    }
    true
}

impl Preferences {
    fn appearance_busy(&self) -> bool {
        let p = self.page_index("appearance");
        self.pages[p].rows.iter().any(|r| r.pending.is_some())
    }

    fn candidate(&self, edit: store::AppearanceEdit) -> Appearance {
        match edit {
            store::AppearanceEdit::Theme(theme) => Appearance {
                theme,
                icon_set: self.appearance.icon_set,
            },
            store::AppearanceEdit::Icons(icon_set) => Appearance {
                theme: self.appearance.theme,
                icon_set,
            },
            store::AppearanceEdit::Reset => Appearance::default(),
        }
    }

    pub(super) fn choose_appearance(&mut self, edit: store::AppearanceEdit) {
        if self.appearance_busy() {
            return;
        }
        let index = match edit {
            store::AppearanceEdit::Icons(_) => self.index("appearance", "icon_set"),
            store::AppearanceEdit::Theme(_) | store::AppearanceEdit::Reset => {
                self.index("appearance", "theme")
            }
        };
        let candidate = self.candidate(edit);
        self.appearance_pending = Some(candidate);
        let revision = self.begin_save(index);
        if let Some(native) = &self.native {
            native.save_appearance(edit, index, revision);
            return;
        }
        self.appearance_saved(index, revision, Ok(candidate), None);
    }

    fn sync_rows(&mut self, appearance: Appearance) {
        let p = self.page_index("appearance");
        let values = [
            appearance.theme.slug().to_string(),
            appearance
                .icon_set
                .map(|id| id.slug().to_string())
                .unwrap_or_default(),
        ];
        for (row, value) in self.pages[p].rows.iter_mut().zip(values) {
            row.value = V::String(value.clone());
            if row.pending.is_none() {
                row.edit.replace_text(value);
            }
        }
    }

    pub(super) fn appearance_saved(
        &mut self,
        index: Index,
        revision: Revision,
        result: Result<Appearance, String>,
        warning: Option<String>,
    ) {
        let Some((p, i)) = self.finish_save(index, revision) else {
            return;
        };
        self.appearance_pending = None;
        match result {
            Err(error) => {
                if warning.is_some() {
                    self.pages[p].broken = warning;
                }
                // Resync rows to the last applied snapshot (a reload may
                // have landed while this write was pending) and leave no
                // dirty draft behind to block later reloads. The error is
                // shown from the row itself (above the gallery and inline);
                // unrelated notices are preserved.
                self.sync_rows(self.appearance);
                let page = &mut self.pages[p];
                for row in &mut page.rows {
                    row.dirty = false;
                }
                page.rows[i].error = Some(error);
            }
            Ok(appearance) => {
                self.appearance = appearance;
                self.sync_rows(appearance);
                let page = &mut self.pages[p];
                for row in &mut page.rows {
                    row.error = None;
                    row.dirty = false;
                }
                page.broken = warning;
            }
        }
    }

    pub(super) fn sync_appearance(&mut self, config: &Config) {
        self.appearance = config.appearance;
        let p = self.page_index("appearance");
        if self.pages[p].rows.iter().any(|r| r.pending.is_some()) {
            return;
        }
        self.appearance_pending = None;
        self.sync_rows(config.appearance);
        let page = &mut self.pages[p];
        page.broken = store::broken(config, "appearance");
        for row in &mut page.rows {
            row.error = None;
            row.dirty = false;
        }
    }
}
