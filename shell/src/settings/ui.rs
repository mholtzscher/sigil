//! Rune controls for built-in and schema-defined preferences.
use super::*;
use crate::theme;
use rune::{
    Color, Cx, El, Key, KeyEvent, ScrollSpec, Shortcut, TextStyle, col, el, row, spacer, text,
    text_input, tok::type_,
};
use rune_kit::{Button, ButtonVariant, Kit, Switch};

pub(super) fn record(s: &mut Preferences, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(index) = s.recording else {
        return false;
    };
    if tx.key_repeat() {
        return true;
    }
    let spec = match event.key {
        Key::Escape => {
            s.recording = None;
            return true;
        }
        Key::Backspace if s.pages[index.0].id == "general" => return true,
        Key::Backspace => String::new(),
        _ => {
            let key = tx.physical_key().or_else(|| {
                // Headless key events can omit the physical position.
                let name = match &event.key {
                    Key::Command(c) => c.to_string(),
                    Key::Text(t) if t == " " => "space".into(),
                    Key::Text(t) => t.clone(),
                    Key::Enter => "enter".into(),
                    _ => return None,
                };
                name.parse::<Shortcut>().ok().map(|s| s.physical_key())
            });
            let Some(chord) = key.and_then(|key| Shortcut::from_physical_key(key, event.mods).ok())
            else {
                return true;
            };
            chord.to_string()
        }
    };
    s.recording = None;
    s.save(index, V::String(spec));
    true
}

fn small(label: &str) -> El {
    text(label)
        .font(TextStyle::new(13., 400.).lh(18.))
        .color(Color::srgb(theme::TEXT_MUTED))
        .wrap_anywhere()
}
fn title(label: &str) -> El {
    text(label)
        .font(TextStyle::new(15., 500.))
        .color(Color::srgb(theme::TEXT_STRONG))
}
fn warning(message: &str) -> El {
    text(message)
        .font(type_::LABEL.lh(18.))
        .color(Color::srgb(theme::ERROR))
        .w_full()
        .wrap_anywhere()
}
fn line(label: &str, help: &str, control: El) -> El {
    let mut info = col().min_w(0.).grow(1.).gap(5.).child(title(label));
    if !help.is_empty() {
        info = info.child(small(help).w_full());
    }
    row()
        .w_full()
        .gap(20.)
        .center_y()
        .child(info)
        .child(control)
}
fn group(body: El) -> El {
    body.w_full()
        .px(18.)
        .py(16.)
        .radius(12.)
        .fill(Color::srgb(theme::SURFACE))
        .border(1., Color::srgb(theme::BORDER))
}
fn divider() -> El {
    el().w_full().h(1.).fill(Color::srgb(theme::DIVIDER))
}
fn hotkey_label(value: &str) -> String {
    if value.is_empty() {
        return "Not set".into();
    }
    value
        .parse::<Shortcut>()
        .map(|key| {
            key.keycaps()
                .join(if cfg!(target_os = "macos") { "" } else { " + " })
        })
        .unwrap_or_else(|_| value.into())
}
fn editor(s: &Preferences, index: Index) -> El {
    entry(s, index, None)
}
fn entry(s: &Preferences, index: Index, item: Option<usize>) -> El {
    let (p, i) = index;
    let field = &s.pages[p].schema.fields[i];
    let r = &s.pages[p].rows[i];
    let secret = matches!(field.kind, K::Secret { .. });
    let hint = match field.kind {
        K::Secret { .. } => "New key",
        K::List => "New entry",
        K::Folder => "Folder path",
        _ => "Default",
    };
    let edit = item.map_or(&r.edit, |n| &r.entries[n]);
    let input = text_input(edit, type_::BODY.lh(22.))
        .key(item.map_or_else(|| format!("edit-{p}-{i}"), |n| format!("edit-{p}-{i}-{n}")))
        .label(field.label.clone())
        .single_line()
        .grow(1.)
        .min_w(0.)
        .color(Color::WHITE)
        .placeholder(hint, Color::srgb(theme::PLACEHOLDER))
        .on_edit(move |s: &mut Preferences| {
            let r = s.row(index);
            item.and_then(|n| r.entries.get_mut(n))
                .unwrap_or(&mut r.edit)
        })
        .on_input_change(move |s: &mut Preferences, _| {
            let r = s.row(index);
            r.changed();
        })
        .on_submit(move |s: &mut Preferences, _: &mut Tx| s.commit(index))
        .on_focus_change(move |s: &mut Preferences, focused, _| {
            if !focused && !secret {
                s.commit(index)
            }
        });
    let border = if r.error.is_some() {
        theme::ERROR_BORDER
    } else if edit.focused {
        theme::ACCENT
    } else {
        theme::FIELD_BORDER
    };
    row()
        .min_w(0.)
        .px(10.)
        .h(34.)
        .radius(7.)
        .center_y()
        .fill(Color::srgb(theme::FIELD))
        .border(1., Color::srgb(border))
        .child(input)
}
fn secret(s: &Preferences, index: Index, f: &SettingField, r: &Row, k: &Kit) -> El {
    let mut body = col()
        .w_full()
        .gap(9.)
        .child(title(&f.label))
        .child(small(&f.help).w_full());
    let mut actions = row().w_full().gap(8.).center_y();
    if r.editing {
        actions = actions
            .child(editor(s, index).grow(1.))
            .child(
                Button::new("Cancel")
                    .on_press(move |s: &mut Preferences| {
                        let r = s.row(index);
                        r.revision += 1;
                        r.edit.replace_text("");
                        r.editing = false;
                        r.dirty = false;
                    })
                    .build(k),
            )
            .child(
                Button::new("Save")
                    .variant(ButtonVariant::Submit)
                    .on_press(move |s: &mut Preferences| s.commit(index))
                    .build(k),
            );
    } else {
        let shown = s
            .revealed
            .as_ref()
            .filter(|(id, _)| *id == index && !s.streamer);
        if r.stored {
            body = body.child(small("Stored in Keychain"));
            actions =
                actions
                    .child(
                        title(shown.map_or("••••••••••••", |(_, value)| value.as_str()))
                            .truncate_fade()
                            .grow(1.)
                            .min_w(0.),
                    )
                    .child(
                        Button::new(if shown.is_some() { "Hide" } else { "Reveal" })
                            .disabled(s.streamer)
                            .on_press(move |s: &mut Preferences| s.reveal(index))
                            .build(k),
                    );
        }
        actions = actions.child(
            Button::new(if r.stored { "Replace" } else { "Set key" })
                .on_press(move |s: &mut Preferences, tx: &mut Tx| {
                    s.conceal();
                    let r = s.row(index);
                    r.revision += 1;
                    r.editing = true;
                    tx.focus(format!("edit-{}-{}", index.0, index.1), true);
                })
                .build(k),
        );
        if r.stored {
            actions = actions.child(
                Button::new("Remove")
                    .variant(ButtonVariant::Danger)
                    .on_press(move |s: &mut Preferences| s.submit_change(index, Change::Remove))
                    .build(k),
            );
        }
    }
    body.child(actions)
}
fn control(s: &Preferences, index: Index, k: &Kit) -> El {
    let (p, i) = index;
    let page = &s.pages[p];
    let r = &page.rows[i];
    let f = &page.schema.fields[i];
    let body = match &f.kind {
        K::Secret { .. } => secret(s, index, f, r, k),
        K::Toggle => {
            let on = r.value == V::Bool(true);
            line(
                &f.label,
                &f.help,
                Switch::new(on)
                    .label(&f.label)
                    .hide_label()
                    .on_toggle(move |s: &mut Preferences| s.save(index, V::Bool(!on)))
                    .build(k),
            )
        }
        K::Hotkey => {
            let armed = s.recording == Some(index);
            let caption = if armed {
                "Press keys…".into()
            } else {
                hotkey_label(&display(&r.value))
            };
            let help = if armed && page.id == "general" {
                "Escape cancels."
            } else if armed {
                "Backspace clears. Escape cancels."
            } else if p == 0 {
                "Open or hide Sigil from any app."
            } else {
                &f.help
            };
            line(
                &f.label,
                help,
                Button::new(caption)
                    .variant(if armed {
                        ButtonVariant::Submit
                    } else {
                        ButtonVariant::Neutral
                    })
                    .on_press(move |s: &mut Preferences| {
                        s.recording = Some(index);
                        s.row(index).error = None;
                    })
                    .build(k)
                    .key(format!("record-{}", f.key)),
            )
        }
        K::Choice(options) => {
            let mut group = col()
                .w_full()
                .gap(8.)
                .child(title(&f.label))
                .child(small(&f.help).w_full());
            for chunk in options.chunks(4) {
                let mut buttons = row().gap(6.);
                for (value, label) in chunk {
                    let v = V::String(value.clone());
                    let active = r.value == v;
                    buttons = buttons.child(
                        Button::new(label)
                            .variant(if active {
                                ButtonVariant::Submit
                            } else {
                                ButtonVariant::Neutral
                            })
                            .pressed(active)
                            .on_press(move |s: &mut Preferences| s.save(index, v.clone()))
                            .build(k),
                    );
                }
                group = group.child(buttons);
            }
            group
        }
        K::List | K::Folder | K::Text | K::Validated { .. } => {
            let mut fields = col()
                .w_full()
                .gap(8.)
                .child(title(&f.label))
                .child(small(&f.help).w_full());
            if !matches!(f.kind, K::List) {
                fields.child(editor(s, index).w_full())
            } else {
                for n in 0..r.entries.len() {
                    fields = fields.child(
                        row()
                            .w_full()
                            .gap(10.)
                            .center_y()
                            .child(entry(s, index, Some(n)).grow(1.))
                            .child(
                                Button::new("Remove")
                                    .on_press(move |s: &mut Preferences| {
                                        let r = s.row(index);
                                        if n < r.entries.len() {
                                            r.entries.remove(n);
                                            r.changed();
                                            s.commit(index);
                                        }
                                    })
                                    .build(k),
                            ),
                    );
                }
                fields.child(
                    row().child(
                        Button::new("Add entry")
                            .on_press(move |s: &mut Preferences, tx: &mut Tx| {
                                let r = s.row(index);
                                let n = r.entries.len();
                                r.entries.push(TextEdit::new(""));
                                r.changed();
                                tx.focus(format!("edit-{p}-{i}-{n}"), true);
                            })
                            .build(k),
                    ),
                )
            }
        }
        K::Number { .. } => line(&f.label, &f.help, editor(s, index).w(134.)),
    };
    let mut content = col().w_full().gap(7.).child(body);
    if let Some(error) = &r.error {
        content = content.child(warning(error));
    }
    content.key(format!("setting-{}", f.key))
}

pub(super) fn view(s: &Preferences, cx: &mut Cx<Preferences>) -> El {
    let mut k = Kit::neutral(true);
    k.c.bg_accent = Color::srgb(theme::ACCENT);
    k.c.border_focus = Color::srgb(theme::ACCENT);
    k.c.text_accent = Color::srgb(theme::ACCENT);
    k.c.submit_fg = Color::srgb(theme::ON_ACCENT);
    let page = &s.pages[s.page];
    let compact = cx.window_height() < 620.;
    // Leave room for the heading and macOS title bar just above compact height.
    let tight = !compact && cx.window_height() < 650.;
    let mut nav = col()
        .key("settings-nav")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .w(204.)
        .h_full()
        .fill(Color::srgb(theme::SIDEBAR))
        .px(12.)
        .py(if compact || tight { 8. } else { 18. })
        .gap(if tight { 1. } else { 2. });
    if !compact {
        nav = nav.child(
            text("Settings")
                .font(TextStyle::new(19., 600.))
                .color(Color::WHITE)
                .mt(if cfg!(target_os = "macos") { 12. } else { 0. })
                .ml(10.)
                .mb(12.),
        );
    }
    for (i, tab) in s.pages.iter().enumerate() {
        if tab.id == PLUGINS[0].0 {
            nav = nav.child(small("Plugins").ml(10.).mt(12.).mb(5.));
        }
        let active = s.page == i;
        let icon = s
            .symbols
            .tile(&s.icons, tab.icon, s.native.is_none())
            .unwrap_or_else(el);
        let entry = row()
            .key(format!("page-{}", tab.id))
            .role("button")
            .label(tab.title)
            .focusable(true)
            .w_full()
            .h(if compact { 30. } else { 36. })
            .px(9.)
            .gap(11.)
            .center_y()
            .radius(9.)
            .hover(Color::WHITE.alpha(0.08))
            .child(icon)
            .child(title(tab.title))
            .on_press(move |s: &mut Preferences, tx: &mut Tx| s.select(i, tx));
        nav = nav.child(if active {
            entry.fill(Color::srgb(theme::SELECTION)).child(
                el().pin(Some(0.), Some(8.), None, Some(8.))
                    .w(3.)
                    .radius(1.5)
                    .fill(Color::srgb(theme::ACCENT)),
            )
        } else {
            entry
        });
    }
    let mut heading = row()
        .w_full()
        .center_y()
        .child(
            text(page.title)
                .font(TextStyle::new(25., 600.))
                .color(Color::WHITE),
        )
        .child(spacer());
    if s.streamer {
        heading = heading.child(small("Streamer mode on"))
    }
    let mut body = col()
        .key("settings-body")
        .grow(1.)
        .min_w(0.)
        .h_full()
        .padding(28.)
        .gap(16.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(heading);
    if let Some(reason) = &page.broken {
        let banner = col()
            .w_full()
            .padding(14.)
            .radius(9.)
            .gap(6.)
            .fill(Color::srgb(theme::ERROR_SURFACE))
            .child(warning(reason));
        body=body.child(if page.id=="quicklinks"{
            banner.child(small("Repair [plugins.quicklinks] in config.toml, then restart Sigil to enable Quicklinks.").w_full())
                .child(row().child(Button::new("Reveal config.toml").on_press(|s:&mut Preferences,tx:&mut Tx|{
                    if let Some(path)=s.native.as_ref().and_then(|n|n.path()) && tx.reveal_path(path).is_err(){
                        s.notice=Some("Could not reveal config.toml.".into());
                    }
                }).build(&k)))
        }else{banner.child(small("Showing defaults. Save a setting to repair this section.").w_full())});
    }
    if let Some(note) = &s.notice {
        body = body.child(warning(note))
    }
    if page.id == "hotkeys" {
        body = body.child(
            small("Select a shortcut and press the new keys. Backspace clears it. Escape cancels.")
                .w_full(),
        );
    }
    let mut fields = col().gap(15.);
    if page.id == "updates" {
        let version = format!("v{}", s.version);
        fields = fields
            .child(line(
                "Installed version",
                "",
                title(&version).max_w(300.).wrap_anywhere(),
            ))
            .child(divider());
    }
    for i in 0..page.rows.len() {
        if i > 0 {
            fields = fields.child(divider());
        }
        fields = fields.child(control(s, (s.page, i), &k));
    }
    if page.id == "general" {
        fields = fields.child(divider()).child(line(
            "Streamer mode",
            "Mask sensitive results, queries and feedback.",
            Switch::new(s.streamer)
                .label("Streamer mode")
                .hide_label()
                .on_toggle(Preferences::toggle_streamer)
                .build(&k),
        ));
        if s.login.is_supported() {
            let help = match s.login {
                LoginItemStatus::RequiresApproval => "Allow Sigil in system login settings.",
                LoginItemStatus::NotFound => "Install the application to enable this option.",
                _ => "Start Sigil in the background when you sign in.",
            };
            fields = fields.child(divider()).child(line(
                "Launch at login",
                help,
                Switch::new(s.login.is_enabled())
                    .label("Launch at login")
                    .hide_label()
                    .on_toggle(Preferences::toggle_login)
                    .build(&k),
            ));
        }
    }
    if page.id == "quicklinks" {
        fields = fields.child(line(
            "Quicklinks",
            "Create, edit, and delete links in Sigil.",
            Button::new("Manage in Sigil")
                .disabled(
                    page.broken.is_some()
                        || !s
                            .manifests
                            .iter()
                            .any(|m| m.id.0 == "quicklinks" && !m.commands.is_empty()),
                )
                .on_press(Preferences::manage)
                .build(&k),
        ));
    }
    body = body.child(group(fields));
    if page.id == "calendar" {
        use sigil_calendar::Access;
        let access = if s.native.is_some() {
            crate::calendar::access()
        } else {
            Access::Denied
        };
        let message = match access {
            Access::Unsupported => "Calendar requires macOS.",
            Access::Readable => "Sigil can read your calendars. It never changes events.",
            Access::Unknown => {
                "Enable Calendar and allow full access so Sigil can read meetings. Sigil never changes events."
            }
            Access::Denied | Access::Restricted | Access::WriteOnly => {
                "Calendar access is blocked. Allow full access in System Settings → Privacy & Security → Calendars. Sigil only reads events."
            }
        };
        body = body.child(small(message).w_full());
    }
    if page.id == "clipboard" {
        body = body.child(
            small("Changing clipboard settings clears the current incognito history.").w_full(),
        );
    }
    row()
        .w_full()
        .h_full()
        .fill(Color::srgb(theme::WINDOW))
        .child(nav)
        .child(el().w(1.).h_full().fill(Color::srgb(theme::DIVIDER)))
        .child(body)
}
