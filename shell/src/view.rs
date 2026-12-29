use crate::{
    Shell,
    navigation::{CachedDetail, Frame, Grid, Layout, QueryMode},
    shell::ShortcutKey,
    theme,
};
use rune::{
    Color, Cx, El, Key, KeyEvent, ScrollSpec, SurfaceFit, Tx, col, el, row, spacer, text,
    text_input, tok::type_,
};
use rune_kit::{CodeView, Kit};
use sigil_core::{Accessory, Icon, ImageSrc, Item, Query};

mod attention;

const RESULT_HEIGHT: f32 = 44.;
const LIST_PREVIEW_WIDTH: f32 = 385.;

fn editor_key(s: &mut Shell, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Modifier { .. }) {
        return false;
    }
    let shortcut = ShortcutKey::capture(ev, tx);
    if (ev.key == Key::Escape && s.input.preedit().is_none())
        || shortcut.matches("cmd+e")
        || shortcut.matches("cmd+enter")
    {
        s.close_input_editor(tx);
        return true;
    }
    false
}

fn key(s: &mut Shell, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Modifier { .. }) {
        return false;
    }
    if ev.key == Key::Tab && s.stack.is_empty() {
        if s.list.action.is_none() && !ev.mods.shift {
            s.tab_to_args(tx);
        }
        return true;
    }
    if matches!(s.layout(), Layout::Form(_)) {
        return s.form_key(0, ev, tx);
    }
    let chip = matches!(s.query_mode, QueryMode::Chip { .. });
    let preview = tx
        .text_selection()
        .filter(|_| !s.streamer && s.stack.last().is_some_and(Frame::is_history));
    if chip || preview.is_some() {
        let shortcut = ShortcutKey::capture(ev, tx);
        let copy = shortcut.matches("cmd+c");
        if copy && let Some(selection) = preview {
            // A user selection should reach the normal clipboard watcher, unlike Copy/Paste effects.
            let generation = s.generation;
            tx.copy_then(
                selection.text().to_owned(),
                move |s: &mut Shell, result, tx| {
                    if s.visible && s.generation == generation {
                        let message = match result {
                            Ok(()) => "Copied",
                            Err(rune::CopyError::Superseded) => return,
                            Err(_) => "Clipboard write failed",
                        };
                        s.feedback(message.into(), crate::effects::Hide::Never, tx);
                    }
                },
            );
            return true;
        }
        let cut = shortcut.matches("cmd+x");
        if chip && (copy || cut) {
            s.copy_chip_input(cut, tx);
            return true;
        }
    }
    if s.list.action.is_none()
        && matches!(ev.key, Key::Left | Key::Right | Key::Up | Key::Down)
        && let Layout::Grid(grid) = s.layout()
    {
        let next = grid.step(s.list.index, &ev.key);
        if next != s.list.index {
            s.list.index = next;
            s.refresh_preview();
        }
    } else if !s.shortcut(ev, tx) {
        let active = if chip { &s.chip_input } else { &s.input };
        match ev.key {
            Key::Enter if s.supports_multiline_query() && active.preedit().is_none() => {
                if ev.mods == Default::default() {
                    s.submit(tx);
                } else if ev.mods.shift && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt {
                    if s.query_mode == QueryMode::Bar {
                        s.insert_newline_and_edit(tx);
                    } else if chip {
                        s.open_input_editor(tx);
                    }
                }
                // Consume other modified Enter presses before the single-line field submits.
            }
            Key::Backspace | Key::Delete
                if chip && ev.mods == Default::default() && s.chip_input.preedit().is_none() =>
            {
                s.clear_multiline_chip(tx)
            }
            Key::Up | Key::Down => {
                let old = s.list.index;
                s.list.step(ev.key == Key::Down);
                if s.list.index != old {
                    s.sync_inline_args(Some(tx));
                    s.refresh_preview();
                }
            }
            Key::Escape => {
                if s.list.action.take().is_none() && !s.pop(tx) {
                    s.hide(tx)
                }
            }
            Key::Backspace
                if s.query_mode == QueryMode::Bar
                    && s.input.text.is_empty()
                    && !s.stack.is_empty() =>
            {
                s.pop(tx);
            }
            _ => return false,
        }
    }
    s.scroll(tx);
    true
}

fn muted(label: impl Into<String>) -> El {
    text(label.into())
        .font(type_::LABEL)
        .color(Color::srgb(theme::TEXT_MUTED))
        .truncate_fade()
}

/// Encoded images have stable content IDs, including separate thumbnail IDs.
/// Rune namespaces caller keys separately from paths and encoded-byte hashes.
fn image_source(s: &Shell, source: &ImageSrc, width: f32) -> Option<rune::Image> {
    let cache = s.icons.as_ref()?;
    let image = match source {
        ImageSrc::File(path) => Some(cache.file_scaled(path, width, 2.)),
        ImageSrc::Bytes { id, data } => {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&id.to_be_bytes());
            Some(cache.load_keyed(key, data.clone()))
        }
        ImageSrc::Url(_) => None,
    }?;
    if s.workers.fixture && matches!(source, ImageSrc::Bytes { .. }) {
        image.wait().ok()?;
    }
    image.error().is_none().then_some(image)
}

fn icon(s: &Shell, item: &Item) -> El {
    if let Icon::Emoji(glyph) = &item.icon {
        return text(glyph.to_string())
            .font(rune::TextStyle::new(23., 400.))
            .color(Color::WHITE);
    }
    let tile = |name| s.symbols.tile(s.icons.as_ref()?, name, s.workers.fixture);
    if let Icon::Symbol(name) = item.icon
        && let Some(tile) = tile(name)
    {
        return tile;
    }
    let mut failed_thumbnail = None;
    let image = s.icons.as_ref().and_then(|cache| match &item.icon {
        Icon::Favicon(url) => s.favicons.image(s, url),
        Icon::App(path) => Some(cache.app_icon_scaled(path, 28., 2.)),
        Icon::Themed(name) => Some(cache.themed_icon(&[name], None, 28., 2.)),
        Icon::Image(ImageSrc::File(path)) => {
            let thumbnail = cache.file_scaled(path, 28., 2.);
            if thumbnail.error().is_some()
                && !s.streamer
                && let Some(frame) = s.stack.last().filter(|f| f.is_history())
                && let Some(original) = frame.view.original_image(&item.key)
                && original != path
            {
                failed_thumbnail = Some(thumbnail);
                Some(cache.file_scaled(original, 28., 2.))
            } else {
                Some(thumbnail)
            }
        }
        Icon::Image(src) => image_source(s, src, 28.),
        Icon::File(path) => Some(cache.file_scaled(path, 28., 2.)),
        _ => None,
    });
    // Keep both cache entries mounted even when the original also failed.
    if let Some(image) = image.filter(|i| i.error().is_none() || failed_thumbnail.is_some()) {
        // Mount the pending pixels: dropping the last handle can cancel the decode.
        let mut pixels = el()
            .size(28., 28.)
            .pixels_fit(image.pixels(), SurfaceFit::Fit);
        if let Some(failed) = failed_thumbnail {
            pixels = pixels.child(el().size(0., 0.).pixels(failed.pixels()));
        }
        if image.size().is_some() {
            #[cfg(test)]
            let pixels = pixels.key(format!("loaded-{}", item.key.as_str()));
            return pixels;
        }
        let fallback = if matches!(item.icon, Icon::Favicon(_)) {
            tile("link")
        } else {
            None
        };
        let fallback = fallback.unwrap_or_else(|| letter(item));
        return fallback.child(pixels.size(0., 0.));
    }
    if matches!(item.icon, Icon::Favicon(_))
        && let Some(tile) = tile("link")
    {
        return tile;
    }
    letter(item)
}
fn letter(item: &Item) -> El {
    let colors = [0x4367b6, 0x8c539b, 0x38776a, 0xa25350, 0x956331, 0x456490];
    let hash = item
        .title
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    el().size(28., 28.)
        .radius(8.)
        .fill(Color::srgb(colors[hash % colors.len()]))
        .center()
        .child(
            text(item.title.chars().next().unwrap_or('•').to_string())
                .font(type_::BODY)
                .color(Color::WHITE),
        )
}

fn result(s: &Shell, i: usize, reduced: bool) -> El {
    let mut result = col().w_full();
    if let Some(header) = s.stack.last().and_then(|f| f.headers.get(&i)) {
        result = result.child(
            row()
                .key("section-header")
                .px(12.)
                .h(30.)
                .center_y()
                .child(muted(header)),
        );
    }
    result.child(item_row(s, i, reduced).key("result-item"))
}
fn item_row(s: &Shell, i: usize, reduced: bool) -> El {
    let item = &s.list.hits[i].data;
    let mut line = row()
        .h(RESULT_HEIGHT)
        .w_full()
        .center_y()
        .gap(12.)
        .px(12.)
        .radius(8.);
    if let Some(attention) = item.attention {
        let animate = s.visible && !reduced;
        line = line.child(attention::overlay(attention, animate));
    }
    line = line.child(icon(s, item));
    let title = text(item.title.clone())
        .font(type_::BODY)
        .color(Color::WHITE)
        .truncate_fade();
    let mut info = row().center_y().gap(8.);
    if let Some(attention) = item.attention {
        info = info.child(attention::badge(attention));
    }
    if !s.stack.is_empty()
        && let Some(sub) = &item.subtitle
    {
        info = info.child(muted(sub));
    }
    for accessory in &item.accessories {
        info = info.child(match accessory {
            Accessory::Text(t) => muted(t),
            Accessory::Tag(t) => row()
                .px(7.)
                .radius(5.)
                .fill(Color::WHITE.alpha(0.08))
                .child(muted(t)),
        });
    }
    if !s.stack.is_empty() && (item.subtitle.is_some() || !item.accessories.is_empty()) {
        // In a split pane, give the title and the secondary line independent widths.
        line = line.child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(2.)
                .child(title.w_full())
                .child(info.w_full()),
        );
    } else {
        line = line.child(title);
        if let Some(sub) = &item.subtitle {
            line = line.child(muted(sub));
        }
        line = line.child(spacer()).child(info);
    }
    if s.list.index == i {
        line = line.fill(Color::srgb(theme::SELECTION)).child(
            el().w(3.).radius(1.5).fill(Color::srgb(theme::ACCENT)).pin(
                Some(0.),
                Some(8.),
                None,
                Some(8.),
            ),
        );
    }
    line.on_press(activate(i))
}

fn activate(index: usize) -> impl Fn(&mut Shell, &mut Tx) {
    move |s, tx| {
        if index >= s.list.hits.len() || (s.stack.is_empty() && !s.is_search_current()) {
            return;
        }
        if s.list.index != index {
            s.list.index = index;
            s.sync_inline_args(Some(tx));
            s.refresh_preview();
        }
        s.list.action = None;
        s.execute(0, tx);
    }
}

fn actions(item: &Item, selected: usize, calendar_picker: bool) -> El {
    let mut list = col()
        .key("actions")
        .pin(None, None, Some(12.), Some(50.))
        .w(310.)
        .max_h(360.)
        .padding(8.)
        .radius(12.)
        .fill(Color::srgb(theme::POPOVER))
        .border(1., Color::WHITE.alpha(0.17))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(row().h(32.).center_y().px(10.).child(muted(&item.title)));
    // Only the calendar picker follows its highlight; other panels hint Enter on the primary action.
    let enter = if calendar_picker { selected } else { 0 };
    for (i, a) in item.actions.iter().enumerate() {
        let hint = a
            .shortcut
            .map(|k| k.0)
            .unwrap_or(if i == enter { "Enter" } else { "" });
        list = list.child(
            row()
                .key(format!("action-{i}"))
                .w_full()
                .h(38.)
                .px(10.)
                .center_y()
                .radius(7.)
                .fill(if i == selected {
                    Color::srgb(theme::POPOVER_SELECTION)
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    text(a.title.to_string())
                        .font(type_::BODY)
                        .color(Color::WHITE),
                )
                .child(spacer())
                .child(muted(hint))
                .on_press(move |s: &mut Shell, tx: &mut Tx| {
                    if !s.stack.is_empty() || s.is_search_current() {
                        s.execute(i, tx);
                    }
                }),
        );
    }
    list
}

/// The editor retains keyboard focus while either list is navigated.
pub(crate) fn panel(s: &Shell, cx: &mut Cx<Shell>) -> El {
    // Fixture scenes only: render the exact live reminder card at its
    // overlay bounds (430x144), with no panel around it and no live data.
    if let Some((meeting, busy, failed)) = &s.reminder_fixture {
        let key = meeting.key.clone();
        return crate::popup::card(meeting, *busy, *failed, move |choice| {
            let key = key.clone();
            rune::TxHandler::new::<Shell>(move |s, tx| {
                s.reminder_action(key.clone(), choice.clone(), tx)
            })
        })
        .size(430., 144.);
    }
    let reduced_motion = cx.is_reduced_motion();
    let empty = Query::new(&s.input.text).is_empty();
    let frame = s.stack.last();
    let title = frame.map(|f| f.view.title());
    let divider = || el().w_full().h(1.).fill(Color::WHITE.alpha(0.10));
    let mut panel = col()
        .key("panel")
        .w_full()
        .h_full()
        .radius(16.)
        .clip_rounded(16.)
        .fill(Color::srgb(theme::WINDOW))
        .border(1., Color::WHITE.alpha(0.16))
        .child(query_header(s))
        .child(divider().key("header-divider"));
    // Alt and pointer input can arrive before the next render.
    if s.streamer
        && let Some(frame) = frame.filter(|f| f.preview.is_some())
    {
        let detail = cx.window_layout("detail");
        let preview = if frame.is_history() {
            cx.window_layout("history-preview")
        } else {
            detail
        };
        panel = panel
            .on_any_press(|s: &mut Shell, _, _, tx| {
                if s.preview_hold.is_some() {
                    s.cancel_preview_reveal();
                } else {
                    tx.live_only();
                }
            })
            .on_wheel(move |s: &mut Shell, event, tx| {
                let inside = |[x, y, w, h]: [f32; 4]| {
                    (x..x + w).contains(&event.x) && (y..y + h).contains(&event.y)
                };
                if s.preview_hold.is_none()
                    || (detail.is_some_and(inside) && preview.is_some_and(inside))
                {
                    return false;
                }
                s.cancel_preview_reveal();
                // Commit the mask and let Rune route this same delta to the scroll view.
                tx.release_wheel_owner();
                true
            });
    }
    let mut footer = row().key("footer").h(42.).px(20.).center_y().gap(16.);
    if s.streamer {
        if frame.is_some_and(|f| f.is_history() || f.preview.is_some()) {
            panel = panel.instant_changes();
        }
        footer = footer.child(
            row()
                .key("streamer-badge")
                .h(24.)
                .px(8.)
                .radius(6.)
                .center_y()
                .fill(Color::srgb(theme::SURFACE))
                .child(
                    text("Streamer")
                        .font(type_::LABEL)
                        .color(Color::srgb(theme::ACCENT)),
                ),
        );
    }
    if let Layout::Form(fields) = s.layout() {
        panel = panel.child(crate::form::body(fields));
        if !fields.edits.is_empty() {
            footer = footer.child(muted("Tab   Next field").key("footer-form-next"));
        }
        footer = footer.child(spacer().key("footer-spacer")).child(
            row()
                .key("footer-form-submit")
                .px(12.)
                .h(30.)
                .radius(6.)
                .center_y()
                .fill(Color::srgb(theme::ACCENT))
                .child(
                    text(format!("{}    ⌘ ↵", fields.form.submit_title))
                        .font(type_::LABEL)
                        .color(Color::srgb(theme::ON_ACCENT)),
                )
                .on_press(Shell::submit_form),
        );
    } else if let Layout::Detail(detail) = s.layout() {
        panel = panel.child(detail_pane(s, detail).w_full());
        footer = footer.child(muted("Esc   Back").key("footer-back"));
    } else if s.query_mode == QueryMode::Editor {
        panel = panel.child(results(s, reduced_motion));
        footer = footer
            .child(muted(title.unwrap_or("Input")).key("footer-title"))
            .child(spacer().key("footer-spacer"))
            .child(muted("New line   Enter").key("footer-editor-enter"))
            .child(
                muted("Done   Esc")
                    .key("footer-editor-done")
                    .on_press(Shell::close_input_editor),
            );
    } else if let Some(hit) = s.list.selected() {
        panel = panel.child(results(s, reduced_motion));
        let title = if matches!(s.layout(), Layout::Grid(_)) {
            Some(hit.data.title.as_str())
        } else {
            title
        };
        footer = footer
            .child(
                muted(title.unwrap_or(if empty { "Suggestions" } else { "Results" }))
                    .key("footer-title"),
            )
            .child(spacer().key("footer-spacer"));
        if let Some(args) = &s.inline_args {
            footer = footer.child(
                muted(match args.focus {
                    crate::inline_args::Focus::Query => "Tab   Arguments",
                    crate::inline_args::Focus::Arg(_) => "Tab   Next",
                })
                .key("footer-inline-args"),
            );
        }
        let calendar_picker = hit.item.plugin == sigil_calendar::ID && hit.data.actions.len() > 1;
        let primary = if calendar_picker {
            if s.list.action.is_none() {
                "Choose link"
            } else {
                "Join"
            }
        } else {
            hit.data.actions.primary().title.as_ref()
        };
        footer = footer
            .child(muted(format!("{primary}   Enter")).key("footer-primary"))
            .child(
                muted("Actions   Cmd+K")
                    .key("footer-actions")
                    .on_press(Shell::toggle_actions),
            );
        if let Some(i) = s.list.action {
            panel = panel.child(actions(&hit.data, i, calendar_picker))
        }
    } else {
        panel = panel.child(col().key("empty-results").grow(1.).center().child(muted(
            if frame.is_some() && empty {
                "No items"
            } else if empty {
                "Type to find an application"
            } else {
                "No matches"
            },
        )));
    }
    panel = panel.child(divider().key("footer-divider")).child(footer);
    if let Some(popup) = crate::inline_args::render_dropdown_popup(s) {
        panel = panel.child(popup);
    }
    if let Some(hud) = &s.hud {
        let toast = row()
            .key("hud")
            .h(40.)
            .px(18.)
            .center_y()
            .radius(10.)
            .fill(Color::srgb(theme::POPOVER))
            .border(1., Color::WHITE.alpha(0.17))
            .child(
                text(hud.message.clone())
                    .font(type_::BODY)
                    .color(Color::WHITE),
            );
        panel = panel.child(toast.pin(Some(16.), None, None, Some(52.)))
    }
    panel
}

fn query_header(s: &Shell) -> El {
    let frame = s.stack.last();
    let title = frame.map(|f| f.view.title());
    let static_header = matches!(s.layout(), Layout::Form(_) | Layout::Detail(_));
    let prompt = frame
        .map_or("Search apps and commands…", |f| {
            if static_header {
                ""
            } else {
                f.view.placeholder()
            }
        })
        .to_owned();
    let header = row().key("query-header").h(60.).px(22.).gap(12.).center_y();
    let mut group = row()
        .key("query-group")
        .gap(12.)
        .grow(1.)
        .min_w(0.)
        .center_y();
    if let Some(title) = title {
        group = group.child(muted(format!("‹  {title}")).key("query-title").on_press(
            |s: &mut Shell, tx: &mut Tx| {
                s.pop(tx);
            },
        ));
    }
    let mode = if static_header || frame.is_none() {
        QueryMode::Bar
    } else {
        s.query_mode
    };
    let field = match mode {
        QueryMode::Editor => {
            return header
                .child(
                    group
                        .child(
                            row()
                                .key("query-editing")
                                .h(26.)
                                .px(10.)
                                .center_y()
                                .radius(6.)
                                .fill(Color::srgb(theme::SURFACE))
                                .border(1., Color::srgb(theme::BORDER))
                                .child(muted("Editing input")),
                        )
                        .child(spacer().key("query-spacer")),
                )
                .child(
                    muted("Esc")
                        .key("query-done")
                        .on_press(Shell::close_input_editor),
                );
        }
        QueryMode::Chip { .. } => {
            group = group.child(query_chip(s));
            text_input(&s.chip_input, type_::TITLE.lh(28.))
                .placeholder("Type or paste to replace…", Color::srgb(theme::PLACEHOLDER))
                .on_edit(|s: &mut Shell| &mut s.chip_input)
                .on_input_change(Shell::handle_chip_input_change)
        }
        QueryMode::Bar => {
            let field = text_input(&s.input, type_::TITLE.lh(28.))
                .read_only(static_header)
                .placeholder(prompt.clone(), Color::srgb(theme::PLACEHOLDER))
                .on_edit(|s: &mut Shell| &mut s.input)
                .on_focus_change(|s: &mut Shell, focused, _| {
                    if focused && s.stack.is_empty() {
                        s.query_focused();
                    }
                })
                .on_input_change(Shell::changed);
            if static_header {
                field.caret_color(Color::TRANSPARENT)
            } else {
                field
            }
        }
    };
    let field = field
        .key("query")
        .label(prompt)
        .single_line()
        .grow(1.)
        .color(Color::WHITE)
        .selection_color(Color::srgb(theme::SELECTION))
        .on_input_key(key)
        .on_input_paste(Shell::handle_bar_paste)
        .on_submit(Shell::submit);
    if frame.is_none()
        && let Some(pills) = crate::inline_args::render_pills(s)
    {
        return header
            .gap(10.)
            .child(field.min_w(72.))
            .child(pills.key("query-args"))
            .child(muted("Esc").key("query-esc"));
    }
    let content = if title.is_none() {
        field
    } else if matches!(s.layout(),Layout::Form(fields) if !fields.edits.is_empty()) {
        group.child(spacer().key("query-spacer"))
    } else {
        group.child(field.min_w(if matches!(mode, QueryMode::Chip { .. }) {
            60.
        } else {
            120.
        }))
    };
    header.child(content).child(muted("Esc").key("query-esc"))
}

fn query_chip(s: &Shell) -> El {
    row()
        .key("query-chip")
        .min_w(0.)
        .h(30.)
        .pl(10.)
        .pr(4.)
        .gap(4.)
        .center_y()
        .radius(7.)
        .fill(Color::srgb(theme::SELECTION))
        .border(1., Color::srgb(theme::FIELD_BORDER))
        .child(
            row()
                .key("query-chip-edit")
                .min_w(0.)
                .h_full()
                .center_y()
                .max_w(240.)
                .child(
                    text(s.chip_summary())
                        .font(type_::LABEL)
                        .color(Color::srgb(theme::TEXT_STRONG))
                        .truncate_fade(),
                )
                .on_press(|s: &mut Shell, tx: &mut Tx| {
                    s.open_input_editor(tx);
                }),
        )
        .child(
            row()
                .key("query-chip-clear")
                .size(20., 20.)
                .center()
                .radius(4.)
                .child(
                    text("×")
                        .font(type_::LABEL)
                        .color(Color::srgb(theme::TEXT_MUTED)),
                )
                .on_press(Shell::clear_multiline_chip),
        )
}

fn input_editor_pane(s: &Shell) -> El {
    let prompt = s
        .stack
        .last()
        .map_or("", |f| f.view.placeholder())
        .to_owned();
    let label = if s.input.is_secure() {
        "Input · Masked".into()
    } else {
        match s.input_line_count() {
            0 => "Input".into(),
            1 => "Input · 1 line".into(),
            n => format!("Input · {n} lines"),
        }
    };
    let header = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(muted(label))
        .child(spacer())
        .child(
            row()
                .gap(6.)
                .center_y()
                .child(
                    text("Done")
                        .font(type_::LABEL)
                        .color(Color::srgb(theme::ACCENT)),
                )
                .on_press(Shell::close_input_editor),
        );
    let editor = text_input(&s.input, rune::TextStyle::new(13., 400.).mono().lh(20.))
        .key("query-editor")
        .return_inserts_newline(true)
        .label("Input")
        .w_full()
        .min_h(20.)
        .color(Color::WHITE)
        .selection_color(Color::srgb(theme::SELECTION))
        .placeholder(prompt, Color::srgb(theme::PLACEHOLDER))
        .on_edit(|s: &mut Shell| &mut s.input)
        .on_input_key(editor_key)
        .on_input_change(Shell::changed);
    col()
        .key("query-editor-pane")
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .padding(16.)
        .gap(10.)
        .child(header)
        .child(
            col()
                .on_press(|_: &mut Shell, tx: &mut Tx| tx.focus("query-editor", false))
                .grow(1.)
                .min_h(0.)
                .w_full()
                .padding(12.)
                .radius(8.)
                .fill(Color::srgb(theme::FIELD))
                .border(1., Color::srgb(theme::FIELD_BORDER))
                .child(
                    col()
                        .key("query-editor-scroll")
                        .grow(1.)
                        .min_h(0.)
                        .w_full()
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(editor),
                ),
        )
}

fn results(s: &Shell, reduced: bool) -> El {
    let (list, width) = if s.list.hits.is_empty() {
        (col().min_h(0.).center().child(muted("No items")), 288.)
    } else if let Layout::Grid(grid) = s.layout() {
        (
            col().min_h(0.).child(viewport(
                grid.rows.len(),
                cell_size(s, grid),
                "grid",
                grid_row,
            )),
            376.,
        )
    } else {
        (
            col().padding(8.).min_h(0.).child(viewport(
                s.list.hits.len(),
                RESULT_HEIGHT,
                "hit",
                move |s, i| result(s, i, reduced),
            )),
            288.,
        )
    };
    let pane = if s.query_mode == QueryMode::Editor {
        input_editor_pane(s)
    } else if let Some(detail) = s.stack.last().and_then(|f| f.preview.as_ref()) {
        detail_pane(s, detail)
    } else {
        return list.grow(1.);
    };
    let mut results = row()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .child(list.w(width))
        .child(el().w(1.).h_full().fill(Color::WHITE.alpha(0.1)))
        .child(pane);
    if !s.streamer
        && let Some(frame) = s.stack.last().filter(|f| f.is_history())
        && let Some(cache) = &s.icons
    {
        for offset in [-1, 1] {
            if let Some(index) = s.list.index.checked_add_signed(offset)
                && let Some(hit) = s.list.hits.get(index)
                // Saved row icons may point to thumbnails. Only warm their originals.
                && let Icon::Image(ImageSrc::File(_)) = &hit.data.icon
                && let Some(path) = frame.view.original_image(&hit.item.key)
            {
                let image = cache.file_scaled(path, LIST_PREVIEW_WIDTH, 2.);
                // Rune's cache uses weak references; keep only the neighboring previews warm.
                results = results.child(el().size(0., 0.).pixels(image.pixels()));
            }
        }
    }
    results
}

static EYE_OFF: rune::Icon = rune::Icon {
    name: "hidden-preview",
    view: 24.,
    body: r#"<path d="M3 3l18 18M10 5.2c5.5-1 9.8 2.1 12 6.8a15 15 0 0 1-2.5 3.6M6.4 6.4A14 14 0 0 0 2 12c3.4 7 10.2 9 15.6 5.6M9.9 9.9a3 3 0 0 0 4.2 4.2" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

fn reveal_hint(s: &Shell, pane: El) -> El {
    if s.query_mode == QueryMode::Editor || s.list.action.is_some() {
        return pane;
    }
    let hint = if cfg!(target_os = "macos") {
        "Hold Option to reveal"
    } else {
        "Hold Alt to reveal"
    };
    pane.child(
        text(hint)
            .font(type_::BODY)
            .color(Color::srgb(theme::ACCENT))
            .wrap_anywhere(),
    )
    .child(
        text("Others can see it on screen.")
            .font(type_::LABEL)
            .color(Color::srgb(theme::TEXT_MUTED))
            .wrap_anywhere(),
    )
}

fn history_preview(
    s: &Shell,
    detail: &CachedDetail,
    preview_size: impl FnOnce(&rune::Image) -> Option<[u32; 2]>,
) -> El {
    let mut card = col()
        .w_full()
        .radius(12.)
        .clip_rounded(12.)
        .fill(Color::srgb(theme::SURFACE))
        .border(1., Color::srgb(theme::BORDER))
        .key("history-preview")
        .h(0.)
        .grow(1.)
        .min_h(178.)
        .center();
    if detail.hidden {
        let accent = Color::srgb(theme::ACCENT);
        return reveal_hint(
            s,
            card.gap(8.)
                .child(
                    el().size(48., 48.)
                        .radius(24.)
                        .center()
                        .fill(accent.alpha(0.10))
                        .child(rune::icon(&EYE_OFF, 24.).color(accent)),
                )
                .child(
                    text(&detail.markdown)
                        .font(type_::BODY)
                        .color(Color::WHITE)
                        .wrap_anywhere(),
                ),
        );
    }
    let mut content = col()
        .w_full()
        .h_full()
        .padding(16.)
        .gap(12.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if let Some(source) = &detail.image {
        let preview = if let Some(image) = image_source(s, source, LIST_PREVIEW_WIDTH) {
            let visible = if preview_size(&image).is_none()
                && let Some(hit) = s.list.selected()
                && let Icon::Image(source) = &hit.data.icon
                && let Some(thumbnail) = image_source(s, source, 28.)
            {
                // Keep the full decode alive while the row thumbnail fills the card.
                card = card.child(el().size(0., 0.).pixels(image.pixels()));
                thumbnail
            } else {
                image
            };
            if detail.markdown.is_empty() {
                return card.pixels_fit(visible.pixels(), SurfaceFit::Fit);
            }
            el().w_full()
                .h(108.)
                .pixels_fit(visible.pixels(), SurfaceFit::Fit)
        } else {
            muted("Image unavailable")
        };
        if detail.markdown.is_empty() {
            return card.child(preview);
        }
        content = content.child(preview);
    }
    card.child(
        content.child(
            text(&detail.markdown)
                .selectable(!s.streamer)
                .preserve_focus_on_press(true)
                .w_full()
                .wrap_anywhere()
                .font(type_::BODY.lh(22.))
                .color(Color::WHITE),
        ),
    )
}

pub(super) fn detail_pane(s: &Shell, detail: &CachedDetail) -> El {
    detail_pane_with_size(s, detail, rune::Image::size)
}

pub(super) fn detail_pane_with_size(
    s: &Shell,
    detail: &CachedDetail,
    preview_size: impl FnOnce(&rune::Image) -> Option<[u32; 2]>,
) -> El {
    let history = s.stack.last().is_some_and(Frame::is_history);
    let mut pane = col()
        .key("detail")
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .padding(22.)
        .gap(if history { 12. } else { 16. })
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let width = if matches!(s.layout(), Layout::Detail(_)) {
        674.
    } else if matches!(s.layout(), Layout::Grid(_)) {
        297.
    } else {
        LIST_PREVIEW_WIDTH
    };
    // Never fade the outgoing content over a masked preview.
    if s.streamer {
        pane = pane.instant_changes().transition(rune::Transition::none());
    }
    if history {
        pane = pane.child(history_preview(s, detail, preview_size));
    } else if let Some(source) = &detail.image
        && let Some(visible) = image_source(s, source, width)
    {
        let preview = el().w_full();
        let height = visible.size().map_or(width * 0.5, |[w, h]| {
            (width * h as f32 / w.max(1) as f32).clamp(1., 380.)
        });
        pane = pane.child(
            preview
                .h(height)
                .pixels_fit(visible.pixels(), SurfaceFit::Fit),
        );
    }
    if !history && !detail.markdown.is_empty() {
        pane = pane.child(match detail.language {
            Some(language) => CodeView::shared(detail.markdown.clone())
                .plain()
                .selection_color(Color::srgb(theme::SELECTION))
                .language(language)
                .wrap_anywhere(true)
                .line_numbers(false)
                .build(&Kit::neutral(true)),
            None => text(&detail.markdown)
                .w_full()
                .wrap_anywhere()
                .font(type_::BODY.lh(22.))
                .color(Color::WHITE),
        });
    }
    if !history && detail.hidden {
        pane = reveal_hint(s, pane);
    }
    if !detail.metadata.is_empty() {
        let divider = || el().w_full().h(1.).fill(Color::WHITE.alpha(0.1));
        let meta_row = |key: &std::rc::Rc<str>, value: &std::rc::Rc<str>| {
            let value = text(value)
                .font(type_::LABEL)
                .color(Color::WHITE)
                .grow(1.)
                .min_w(0.);
            row()
                .gap(12.)
                .w_full()
                .child(
                    text(key)
                        .font(type_::LABEL)
                        .color(Color::srgb(theme::TEXT_MUTED))
                        .truncate_fade()
                        .w(96.),
                )
                .child(if history {
                    value.truncate_fade()
                } else {
                    value.wrap_anywhere()
                })
        };
        if history {
            // Reserve four rows so the optional Filename row never moves
            // the preview or public metadata; more rows grow past it.
            let mut rows = col()
                .w_full()
                .gap(12.)
                .min_h(1. + 4. * type_::LABEL.line_px() + 4. * 12.);
            rows = rows.child(divider());
            for (key, value, _) in &detail.metadata {
                rows = rows.child(meta_row(key, value));
            }
            pane = pane.child(rows);
        } else {
            pane = pane.child(divider());
            for (key, value, _) in &detail.metadata {
                pane = pane.child(meta_row(key, value));
            }
        }
    }
    pane
}

fn cell_size(s: &Shell, grid: &Grid) -> f32 {
    let width = if s.query_mode == QueryMode::Editor
        || s.stack.last().is_some_and(|f| f.preview.is_some())
    {
        354.
    } else {
        696.
    };
    (width / grid.columns as f32).min(104.)
}
fn viewport(
    count: usize,
    height: f32,
    prefix: &'static str,
    build: impl Fn(&Shell, usize) -> El + 'static,
) -> El {
    col()
        .key("viewport")
        .w_full()
        .min_h(0.)
        .grow(1.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .growth(rune::GrowthSpec::default())
                .virtual_rows(
                    count,
                    height,
                    move |_: &Shell, i| format!("{prefix}-{i}").into(),
                    build,
                ),
        )
}
fn grid_row(s: &Shell, i: usize) -> El {
    let Layout::Grid(grid) = s.layout() else {
        return el();
    };
    let Some(range) = grid.rows.get(i) else {
        return el();
    };
    if let [hit] = s.list.hits.as_slice()
        && matches!(hit.data.icon, Icon::Symbol(_))
    {
        let mut message = col().w_full().h(260.).center().gap(14.);
        if let Some(header) = s.stack.last().and_then(|f| f.headers.get(&0)) {
            message = message.child(muted(header))
        }
        return message
            .child(icon(s, &hit.data))
            .child(text(&hit.data.title).font(type_::BODY).color(Color::WHITE))
            .on_press(activate(0));
    }
    let side = cell_size(s, grid);
    let mut line = row().w_full().px(10.).h(side);
    for j in range.clone() {
        let item = &s.list.hits[j].data;
        let glyph = match &item.icon {
            Icon::Emoji(g) => text(g.to_string())
                .font(rune::TextStyle::new((side * 0.56).min(46.), 400.))
                .color(Color::WHITE),
            Icon::Image(src) => image_source(s, src, side).map_or_else(
                || letter(item),
                |im| {
                    el().size(side - 8., side - 8.)
                        .pixels_fit(im.pixels(), SurfaceFit::Fit)
                },
            ),
            _ => icon(s, item),
        };
        let fill = if s.list.index == j {
            Color::srgb(theme::SELECTION)
        } else {
            Color::TRANSPARENT
        };
        line = line.child(
            el().size(side, side)
                .radius((side * 0.14).clamp(6., 12.))
                .fill(fill)
                .center()
                .label(item.title.clone())
                .child(glyph)
                .on_press(activate(j)),
        );
    }
    if let Some(header) = s.stack.last().and_then(|f| f.headers.get(&range.start)) {
        col()
            .w_full()
            .child(row().px(20.).h(30.).center_y().child(muted(header)))
            .child(line)
    } else {
        line
    }
}
