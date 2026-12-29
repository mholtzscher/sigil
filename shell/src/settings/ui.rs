//! Rune controls for built-in and schema-defined preferences.
use super::*;
use crate::theme::Theme;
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

fn small(label: &str, theme: &Theme) -> El {
    text(label)
        .font(TextStyle::new(13., 400.).lh(18.))
        .color(Color::srgb(theme.colors.text_muted))
        .wrap_anywhere()
}
fn title(label: &str, theme: &Theme) -> El {
    text(label)
        .font(TextStyle::new(15., 500.))
        .color(Color::srgb(theme.colors.text_strong))
}
pub(super) fn warning(message: &str, theme: &Theme) -> El {
    text(message)
        .font(type_::LABEL.lh(18.))
        .color(Color::srgb(theme.colors.error))
        .w_full()
        .wrap_anywhere()
}
fn line(label: &str, help: &str, control: El, theme: &Theme) -> El {
    let mut info = col().min_w(0.).grow(1.).gap(5.).child(title(label, theme));
    if !help.is_empty() {
        info = info.child(small(help, theme).w_full());
    }
    row()
        .w_full()
        .gap(20.)
        .center_y()
        .child(info)
        .child(control)
}
fn group(body: El, theme: &Theme) -> El {
    body.w_full()
        .px(18.)
        .py(16.)
        .radius(12.)
        .fill(Color::srgb(theme.colors.surface))
        .border(1., Color::srgb(theme.colors.border))
}
fn divider(theme: &Theme) -> El {
    el().w_full().h(1.).fill(Color::srgb(theme.colors.divider))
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
fn editor(s: &Preferences, index: Index, theme: &Theme) -> El {
    entry(s, index, None, theme)
}
fn entry(s: &Preferences, index: Index, item: Option<usize>, theme: &Theme) -> El {
    let (p, i) = index;
    let field = &s.pages[p].schema.fields[i];
    let r = &s.pages[p].rows[i];
    let secret = matches!(field.kind, K::Secret { .. });
    let hint = if is_ssh_passphrase(field) {
        "Passphrase"
    } else {
        match field.kind {
            K::Secret { .. } => "New key",
            K::List => "New entry",
            K::Folder => "Folder path",
            K::File => "File path",
            _ => "Default",
        }
    };
    let edit = item.map_or(&r.edit, |n| &r.entries[n]);
    let input = text_input(edit, type_::BODY.lh(22.))
        .key(item.map_or_else(|| format!("edit-{p}-{i}"), |n| format!("edit-{p}-{i}-{n}")))
        .label(field.label.clone())
        .single_line()
        .grow(1.)
        .min_w(0.)
        .color(Color::srgb(theme.colors.text_strong))
        .placeholder(hint, Color::srgb(theme.colors.placeholder))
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
        theme.colors.error_border
    } else if edit.focused {
        theme.colors.accent
    } else {
        theme.colors.field_border
    };
    row()
        .min_w(0.)
        .px(10.)
        .h(34.)
        .radius(7.)
        .center_y()
        .fill(Color::srgb(theme.colors.field))
        .border(1., Color::srgb(border))
        .child(input)
}
fn secret(s: &Preferences, index: Index, f: &SettingField, r: &Row, k: &Kit, theme: &Theme) -> El {
    let mut body = col()
        .w_full()
        .gap(9.)
        .child(title(&f.label, theme))
        .child(small(&f.help, theme).w_full());
    let ssh = is_ssh_passphrase(f);
    let mut actions = row().w_full().gap(8.).center_y();
    if r.editing {
        actions = actions
            .child(editor(s, index, theme).grow(1.))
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
            .filter(|(id, _)| *id == index && !s.streamer && !ssh);
        if r.stored {
            body = body.child(small("Stored in Keychain", theme));
            actions = actions.child(
                title(
                    shown.map_or("••••••••••••", |(_, value)| {
                        value.as_str()
                    }),
                    theme,
                )
                .truncate_fade()
                .grow(1.)
                .min_w(0.),
            );
            if !ssh {
                actions = actions.child(
                    Button::new(if shown.is_some() { "Hide" } else { "Reveal" })
                        .disabled(s.streamer)
                        .on_press(move |s: &mut Preferences| s.reveal(index))
                        .build(k),
                );
            }
        }
        actions = actions.child(
            Button::new(if ssh && !r.stored {
                "Set passphrase"
            } else if r.stored {
                "Replace"
            } else {
                "Set key"
            })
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
fn control(s: &Preferences, index: Index, k: &Kit, theme: &Theme) -> El {
    let (p, i) = index;
    let page = &s.pages[p];
    let r = &page.rows[i];
    let f = &page.schema.fields[i];
    let body = match &f.kind {
        K::Secret { .. } => secret(s, index, f, r, k, theme),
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
                theme,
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
                theme,
            )
        }
        K::Choice(options) => {
            let mut group = col()
                .w_full()
                .gap(8.)
                .child(title(&f.label, theme))
                .child(small(&f.help, theme).w_full());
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
                .child(title(&f.label, theme))
                .child(small(&f.help, theme).w_full());
            if !matches!(f.kind, K::List) {
                fields.child(editor(s, index, theme).w_full())
            } else {
                for n in 0..r.entries.len() {
                    fields = fields.child(
                        row()
                            .w_full()
                            .gap(10.)
                            .center_y()
                            .child(entry(s, index, Some(n), theme).grow(1.))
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
        K::File => {
            let fields = col()
                .w_full()
                .gap(8.)
                .child(title(&f.label, theme))
                .child(small(&f.help, theme).w_full());
            fields.child(
                row()
                    .w_full()
                    .gap(8.)
                    .center_y()
                    .child(editor(s, index, theme).grow(1.).min_w(0.))
                    .child(
                        Button::new("Browse…")
                            .disabled(r.browse.is_some())
                            .on_press(move |s: &mut Preferences, tx: &mut Tx| {
                                s.browse_file(index, tx)
                            })
                            .build(k),
                    ),
            )
        }
        K::Number { .. } => line(&f.label, &f.help, editor(s, index, theme).w(134.), theme),
    };
    let mut content = col().w_full().gap(7.).child(body);
    if let Some(error) = &r.error {
        content = content.child(warning(error, theme));
    }
    content.key(format!("setting-{}", f.key))
}

pub(super) fn view(s: &Preferences, cx: &mut Cx<Preferences>) -> El {
    let theme = s.appearance.theme.theme();
    let c = &theme.colors;
    let mut k = Kit::neutral(true);
    k.c.page = Color::srgb(c.window);
    k.c.bg_base = Color::srgb(c.window);
    k.c.bg_deep = Color::srgb(c.field);
    k.c.layer_01 = Color::srgb(c.surface);
    k.c.layer_02 = Color::srgb(c.popover);
    k.c.text_base = Color::srgb(c.text_strong);
    k.c.text_muted = Color::srgb(c.text_muted);
    k.c.text_faint = Color::srgb(c.placeholder);
    k.c.icon_base = Color::srgb(c.text_strong);
    k.c.icon_muted = Color::srgb(c.text_muted);
    k.c.icon_accent = Color::srgb(c.accent_text);
    k.c.border_muted = Color::srgb(c.divider);
    k.c.border_base = Color::srgb(c.border);
    k.c.border_strong = Color::srgb(c.field_border);
    k.c.surface_base = Color::srgb(c.surface);
    k.c.surface_raised = Color::srgb(c.popover);
    k.c.bg_accent = Color::srgb(c.accent);
    k.c.border_focus = Color::srgb(c.accent);
    k.c.text_accent = Color::srgb(c.accent_text);
    k.c.text_contrast = Color::srgb(c.on_accent);
    k.c.submit_fg = Color::srgb(c.on_accent);
    k.c.submit_icon = Color::srgb(c.on_accent);
    // Tokens actually read by the controls used here (Switch raised path,
    // Neutral/Submit/Danger buttons): knob + off-track layer, neutral and
    // solid button fills, hover/press overlays, danger ink.
    k.c.knob = Color::srgb(c.text_strong);
    k.c.knob_on = Color::srgb(c.on_accent);
    k.c.layer_04 = Color::srgb(c.field);
    k.c.bg_button_neutral = Color::srgb(c.surface);
    k.c.bg_contrast = Color::srgb(c.accent);
    k.c.bg_icon_button_contrast = Color::srgb(c.accent);
    k.c.hover = Color::WHITE.alpha(0.08);
    k.c.pressed = Color::WHITE.alpha(0.14);
    k.c.contrast_hover = Color::WHITE.alpha(0.10);
    k.c.contrast_pressed = Color::WHITE.alpha(0.20);
    k.c.danger.fg = Color::srgb(c.error);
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
        .fill(Color::srgb(c.sidebar))
        .px(12.)
        .py(if compact || tight { 4. } else { 10. })
        .gap(1.);
    if !compact {
        nav = nav.child(
            text("Settings")
                .font(TextStyle::new(19., 600.))
                .color(Color::srgb(theme.colors.text_strong))
                .mt(if cfg!(target_os = "macos") {
                    if tight { 2. } else { 8. }
                } else {
                    0.
                })
                .ml(10.)
                .mb(if tight { 4. } else { 8. }),
        );
    }
    for (i, tab) in s.pages.iter().enumerate() {
        if tab.id == PLUGINS[0].0 {
            nav = nav.child(
                small("Plugins", theme)
                    .ml(10.)
                    .mt(if compact || tight { 6. } else { 8. })
                    .mb(if compact || tight { 2. } else { 3. }),
            );
        }
        let active = s.page == i;
        let icon = s
            .symbols
            .tile(&s.icons, s.appearance.icons(), tab.icon, s.native.is_none())
            .unwrap_or_else(el);
        let icon = theme.selected_icon(icon, active, 28.);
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
            .child(
                text(tab.title)
                    .font(TextStyle::new(15., 500.))
                    .color(Color::srgb(if active {
                        c.on_selection
                    } else {
                        c.text_strong
                    })),
            )
            .on_press(move |s: &mut Preferences, tx: &mut Tx| s.select(i, tx));
        nav = nav.child(if active { theme.selected(entry) } else { entry });
    }
    let mut heading = row()
        .w_full()
        .center_y()
        .child(
            text(page.title)
                .font(TextStyle::new(25., 600.))
                .color(Color::srgb(theme.colors.text_strong)),
        )
        .child(spacer());
    if s.streamer {
        heading = heading.child(small("Streamer mode on", theme))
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
            .key("settings-banner")
            .w_full()
            .padding(14.)
            .radius(9.)
            .gap(6.)
            .fill(Color::srgb(c.error_surface))
            .child(warning(reason, theme));
        body=body.child(if page.id=="quicklinks"{
            banner.child(small("Repair [plugins.quicklinks] in config.toml, then restart Sigil to enable Quicklinks.", theme).w_full())
                .child(row().child(Button::new("Reveal config.toml").on_press(|s:&mut Preferences,tx:&mut Tx|{
                    if let Some(path)=s.native.as_ref().and_then(|n|n.path()) && tx.reveal_path(path).is_err(){
                        s.notice=Some("Could not reveal config.toml.".into());
                    }
                }).build(&k)))
        }else if page.id=="appearance"{
            banner.child(small("The invalid value was ignored and the valid choice is shown. It stays in config.toml until you save that setting or reset appearance.", theme).w_full())
        }else{banner.child(small("Showing defaults. Save a setting to repair this section.", theme).w_full())});
    }
    if let Some(note) = &s.notice {
        body = body.child(warning(note, theme).key("settings-notice"))
    }
    if page.id == "appearance" {
        for (i, row) in page.rows.iter().enumerate() {
            if let Some(error) = &row.error {
                body = body.child(warning(error, theme).key(format!("appearance-error-{i}")));
            }
        }
    }
    if page.id == "hotkeys" {
        body = body.child(
            small(
                "Select a shortcut and press the new keys. Backspace clears it. Escape cancels.",
                theme,
            )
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
                title(&version, theme).max_w(300.).wrap_anywhere(),
                theme,
            ))
            .child(divider(theme));
    }
    if page.id == "appearance" {
        fields = fields.child(super::appearance::view(s, &k));
    } else {
        for i in 0..page.rows.len() {
            if i > 0 {
                fields = fields.child(divider(theme));
            }
            fields = fields.child(control(s, (s.page, i), &k, theme));
        }
    }
    if page.id == "general" {
        fields = fields.child(divider(theme)).child(line(
            "Streamer mode",
            "Mask sensitive results, queries and feedback.",
            Switch::new(s.streamer)
                .label("Streamer mode")
                .hide_label()
                .on_toggle(Preferences::toggle_streamer)
                .build(&k),
            theme,
        ));
        if s.login.is_supported() {
            let help = match s.login {
                LoginItemStatus::RequiresApproval => "Allow Sigil in system login settings.",
                LoginItemStatus::NotFound => "Install the application to enable this option.",
                _ => "Start Sigil in the background when you sign in.",
            };
            fields = fields.child(divider(theme)).child(line(
                "Launch at login",
                help,
                Switch::new(s.login.is_enabled())
                    .label("Launch at login")
                    .hide_label()
                    .on_toggle(Preferences::toggle_login)
                    .build(&k),
                theme,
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
            theme,
        ));
    }
    body = body.child(group(fields, theme).key(format!("settings-fields-{}", page.id)));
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
        body = body.child(small(message, theme).w_full());
    }
    if page.id == "clipboard" {
        body = body.child(
            small(
                "Changing clipboard settings clears the current incognito history.",
                theme,
            )
            .w_full(),
        );
    }
    row()
        .w_full()
        .h_full()
        .fill(Color::srgb(c.window))
        .child(nav)
        .child(el().w(1.).h_full().fill(Color::srgb(c.divider)))
        .child(body)
}
