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

const RESULT_HEIGHT: f32 = 44.;
const LIST_PREVIEW_WIDTH: f32 = 385.;
const LIST_WIDTH: f32 = 288.;

static SEARCH: rune::Icon = rune::Icon {
    name: "clipboard-search",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6" stroke-linecap="round"/></g>"#,
};

static SHIELD: rune::Icon = rune::Icon {
    name: "streamer-shield",
    view: 24.,
    body: r#"<path d="M12 2 3.5 5.5V11c0 5 3 8.5 8.5 11 5.5-2.5 8.5-6 8.5-11V5.5Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/>"#,
};
static LOCK: rune::Icon = rune::Icon {
    name: "private-search",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2"><rect x="4" y="10" width="16" height="12" rx="3"/><path d="M7 10V7a5 5 0 0 1 10 0v3"/></g>"#,
};
static EYE_OFF: rune::Icon = rune::Icon {
    name: "hidden-preview",
    view: 24.,
    body: r#"<path d="M3 3l18 18M10 5.2c5.5-1 9.8 2.1 12 6.8a15 15 0 0 1-2.5 3.6M6.4 6.4A14 14 0 0 0 2 12c3.4 7 10.2 9 15.6 5.6M9.9 9.9a3 3 0 0 0 4.2 4.2" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

fn editor_key(s: &mut Shell, ev: &KeyEvent, tx: &mut Tx) -> bool {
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
    if chip {
        let shortcut = ShortcutKey::capture(ev, tx);
        let cut = shortcut.matches("cmd+x");
        if cut || shortcut.matches("cmd+c") {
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
    if s.workers.fixture {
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
    let fallback = || {
        match item.icon {
            Icon::Symbol(name) => tile(name),
            Icon::Image(_) => item.masked_row.as_ref().and_then(|row| tile(row.symbol)),
            Icon::Favicon(_) => tile("link"),
            _ => None,
        }
        .unwrap_or_else(|| letter(item))
    };
    let image = s.icons.as_ref().and_then(|cache| match &item.icon {
        Icon::Symbol(_) => source_app(s, item)
            .and_then(|app| Some(cache.app_icon_scaled(app.path.as_ref()?, 28., 2.))),
        Icon::Favicon(url) => s.favicons.image(s, url),
        Icon::App(path) => Some(cache.app_icon_scaled(path, 28., 2.)),
        Icon::Themed(name) => Some(cache.themed_icon(&[name], None, 28., 2.)),
        Icon::Image(src) => image_source(s, src, 28.),
        Icon::File(path) => Some(cache.file_scaled(path, 28., 2.)),
        _ => None,
    });
    if let Some(image) = image.filter(|i| i.error().is_none()) {
        // Mount the pending pixels: dropping the last handle can cancel the decode.
        let pixels = el()
            .size(28., 28.)
            .pixels_fit(image.pixels(), SurfaceFit::Fit);
        if image.size().is_some() {
            #[cfg(test)]
            let pixels = pixels.key(format!("loaded-{}", item.key.as_str()));
            return pixels;
        }
        return fallback().child(pixels.size(0., 0.));
    }
    fallback()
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

fn result(s: &Shell, i: usize, width: f32) -> El {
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
    result.child(item_row(s, i, width).key("result-item"))
}
fn source_app(s: &Shell, item: &Item) -> Option<std::rc::Rc<crate::symbols::SourceApp>> {
    let bundle = item.masked_row.as_ref()?.source.as_deref()?;
    Some(s.symbols.source_app(bundle, s.workers.fixture))
}

fn history_subtitle(s: &Shell, item: &Item, measure: &str, age: &str, width: f32) -> El {
    let app = source_app(s, item);
    let source = app.as_deref().map_or("", |app| app.short_name());
    let context = match (
        source.is_empty(),
        measure == item.title || measure.is_empty(),
    ) {
        (_, true) => source.to_owned(),
        (true, false) => measure.to_owned(),
        _ => format!("{source} · {measure}"),
    };
    if context.is_empty() {
        return muted(age);
    }
    let full = format!("{context} · {age}");
    // List padding, row padding, icon and gap leave a fixed text column.
    let available = width - 2. * (8. + 12.) - 28. - 12.;
    if rune::text::measure(&full, &[], type_::LABEL, None).0 <= available {
        return muted(full);
    }
    row()
        .center_y()
        .w_full()
        .child(
            muted(if source.is_empty() { measure } else { source })
                .shrink()
                .min_w(0.),
        )
        .child(
            text(format!(" · {age}"))
                .font(type_::LABEL)
                .color(Color::srgb(theme::TEXT_MUTED)),
        )
}

fn item_row(s: &Shell, i: usize, width: f32) -> El {
    let item = &s.list.hits[i].data;
    let mut line = row()
        .h(RESULT_HEIGHT)
        .w_full()
        .center_y()
        .gap(12.)
        .px(12.)
        .radius(8.)
        .child(icon(s, item));
    let title = text(item.title.clone())
        .font(type_::BODY)
        .color(Color::WHITE);
    let mut title = if matches!(item.sensitive.as_deref(), Some("File path" | "Files")) {
        match item.title.rsplit_once('.') {
            Some((_, ext)) if !ext.is_empty() => title
                .truncate_middle_with(rune::text::MiddleTruncate::tail(ext.chars().count() + 1)),
            _ => title.truncate_middle(),
        }
    } else {
        title.truncate_fade()
    };
    let mut info = row().center_y().gap(8.);
    if !s.stack.is_empty()
        && let Some(sub) = &item.subtitle
    {
        info = info.child(if let Some(context) = &item.masked_row {
            history_subtitle(s, item, &context.summary, sub, width)
        } else {
            muted(sub)
        });
    }
    for accessory in &item.accessories {
        let badge = match accessory {
            Accessory::Text(t) => muted(t),
            Accessory::Tag(t) => row()
                .px(7.)
                .radius(5.)
                .fill(Color::WHITE.alpha(0.08))
                .child(muted(t)),
        };
        if item.masked_row.is_some() {
            title = row().center_y().gap(8.).child(title).child(badge);
        } else {
            info = info.child(badge);
        }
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

fn actions(item: &Item, selected: usize) -> El {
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
    for (i, a) in item.actions.iter().enumerate() {
        let hint = a
            .shortcut
            .map(|k| k.0)
            .unwrap_or(if i == 0 { "Enter" } else { "" });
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
    let empty = Query::new(&s.input.text).is_empty();
    let frame = s.stack.last();
    let compact = frame.is_some_and(Frame::is_history) && cx.window_width() < 560.;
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
    let mut footer = row().key("footer").h(42.).px(20.).center_y().gap(16.);
    if compact {
        footer = footer.px(12.).gap(8.);
    }
    if s.streamer {
        if frame.is_some_and(Frame::is_history) {
            panel = panel.instant_changes();
        }
        let accent = Color::srgb(theme::ACCENT);
        footer = footer.child(
            row()
                .key("streamer-badge")
                .h(24.)
                .px(8.)
                .radius(6.)
                .center_y()
                .gap(6.)
                .fill(accent.alpha(0.10))
                .border(1., accent.alpha(0.24))
                .child(rune::icon(&SHIELD, 14.).color(accent))
                .child(text("Streamer Mode").font(type_::LABEL).color(accent)),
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
        panel = panel.child(detail_pane(s, detail, false).w_full());
        footer = footer.child(muted("Esc   Back").key("footer-back"));
    } else if s.query_mode == QueryMode::Editor {
        panel = panel.child(results(s, compact));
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
        panel = panel.child(results(s, compact));
        let title = if matches!(s.layout(), Layout::Grid(_)) {
            Some(hit.data.title.as_str())
        } else {
            title
        };
        let label = muted(title.unwrap_or(if empty { "Suggestions" } else { "Results" }))
            .key("footer-title");
        footer = if compact {
            footer.child(label.w(0.).grow(1.).min_w(0.))
        } else {
            footer.child(label).child(spacer().key("footer-spacer"))
        };
        if let Some(args) = &s.inline_args {
            footer = footer.child(
                muted(match args.focus {
                    crate::inline_args::Focus::Query => "Tab   Arguments",
                    crate::inline_args::Focus::Arg(_) => "Tab   Next",
                })
                .key("footer-inline-args"),
            );
        }
        footer = footer
            .child(
                muted(format!("{}   Enter", hit.data.actions.primary().title))
                    .key("footer-primary"),
            )
            .child(
                muted("Actions   Cmd+K")
                    .key("footer-actions")
                    .on_press(Shell::toggle_actions),
            );
        if let Some(i) = s.list.action {
            panel = panel.child(actions(&hit.data, i))
        }
    } else {
        if frame.is_some_and(Frame::is_history) {
            footer = footer.child(muted(title.unwrap_or_default()).key("footer-title"));
        }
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
    let private = !static_header && s.input.is_secure() && s.query_mode == QueryMode::Bar;
    let prompt = frame
        .map_or("Search apps and commands…", |f| {
            if static_header {
                ""
            } else if private {
                "Search privately…"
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
    if private {
        group = group.child(rune::icon(&LOCK, 16.).color(Color::srgb(theme::ACCENT)));
    } else if frame.is_some_and(Frame::is_history) {
        group = group.child(rune::icon(&SEARCH, 16.).color(Color::srgb(theme::TEXT_MUTED)));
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

fn results(s: &Shell, compact: bool) -> El {
    let list_width = if compact { 204. } else { LIST_WIDTH };
    let (list, width) = if s.list.hits.is_empty() {
        (
            col().min_h(0.).center().child(muted("No items")),
            LIST_WIDTH,
        )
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
                move |s, i| result(s, i, list_width),
            )),
            list_width,
        )
    };
    let pane = if s.query_mode == QueryMode::Editor {
        input_editor_pane(s)
    } else if let Some(detail) = s.stack.last().and_then(|f| f.preview.as_ref()) {
        detail_pane(s, detail, compact)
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
    if !s.streamer {
        for offset in [-1, 1] {
            if let Some(index) = s.list.index.checked_add_signed(offset)
                && let Some(hit) = s.list.hits.get(index)
                && hit.item.plugin == sigil_core::PluginId("clipboard")
                // Only saved rows share their source with the preview. Private originals
                // stay out of the decode queue until selected.
                && let Icon::Image(source @ ImageSrc::File(_)) = &hit.data.icon
                && let Some(image) = image_source(s, source, LIST_PREVIEW_WIDTH)
            {
                // Rune's cache uses weak references; keep only the neighboring previews warm.
                results = results.child(el().size(0., 0.).pixels(image.pixels()));
            }
        }
    }
    results
}

fn hidden_preview() -> El {
    let accent = Color::srgb(theme::ACCENT);
    let key = if cfg!(target_os = "macos") {
        "⌥"
    } else {
        "Alt"
    };
    col()
        .key("hidden-preview")
        .w_full()
        .py(18.)
        .gap(12.)
        .center()
        .child(
            el().size(48., 48.)
                .radius(24.)
                .center()
                .fill(accent.alpha(0.10))
                .child(rune::icon(&EYE_OFF, 24.).color(accent)),
        )
        .child(
            text("Preview hidden")
                .font(type_::TITLE)
                .color(Color::WHITE),
        )
        .child(
            row()
                .center_y()
                .gap(6.)
                .child(muted("Hold"))
                .child(
                    el().h(24.)
                        .px(7.)
                        .center()
                        .radius(5.)
                        .fill(Color::WHITE.alpha(0.06))
                        .border(1., Color::WHITE.alpha(0.16))
                        .child(text(key).font(type_::BODY).color(Color::WHITE)),
                )
                .child(muted("to reveal")),
        )
        .child(muted("Viewers can see the preview."))
}

fn preview_card() -> El {
    col()
        .w_full()
        .radius(12.)
        .clip_rounded(12.)
        .fill(Color::srgb(theme::SURFACE))
        .border(1., Color::srgb(theme::BORDER))
}

fn history_preview(
    s: &Shell,
    detail: &CachedDetail,
    preview_size: impl FnOnce(&rune::Image) -> Option<[u32; 2]>,
) -> El {
    let mut card = preview_card()
        .key("history-preview")
        .h(0.)
        .grow(1.)
        .min_h(178.)
        .center();
    if detail.hidden {
        return card.child(hidden_preview());
    }
    if let Some(source) = &detail.image {
        let Some(image) = image_source(s, source, LIST_PREVIEW_WIDTH) else {
            return card.child(muted("Image unavailable"));
        };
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
        return card.pixels_fit(visible.pixels(), SurfaceFit::Fit);
    }
    card.child(
        col()
            .w_full()
            .h_full()
            .padding(16.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                text(&detail.markdown)
                    .w_full()
                    .wrap_anywhere()
                    .font(type_::BODY.lh(22.))
                    .color(Color::WHITE),
            ),
    )
}

pub(super) fn detail_pane(s: &Shell, detail: &CachedDetail, compact: bool) -> El {
    detail_pane_with_size(s, detail, compact, rune::Image::size)
}

pub(super) fn detail_pane_with_size(
    s: &Shell,
    detail: &CachedDetail,
    compact: bool,
    preview_size: impl FnOnce(&rune::Image) -> Option<[u32; 2]>,
) -> El {
    let history = s
        .list
        .selected()
        .filter(|_| s.stack.last().is_some_and(Frame::is_history));
    let mut pane = col()
        .key("detail")
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .padding(if compact { 12. } else { 22. })
        .gap(if history.is_some() { 12. } else { 16. })
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if s.streamer {
        // Rune otherwise keeps painting the outgoing preview during its exit fade.
        pane = pane.instant_changes().transition(rune::Transition::none());
    }
    let width = if matches!(s.layout(), Layout::Detail(_)) {
        674.
    } else if matches!(s.layout(), Layout::Grid(_)) {
        297.
    } else {
        LIST_PREVIEW_WIDTH
    };
    if history.is_some() {
        pane = pane.child(history_preview(s, detail, preview_size));
    } else if detail.hidden {
        pane = pane.child(preview_card().child(hidden_preview()));
    } else if let Some(source) = &detail.image
        && let Some(image) = image_source(s, source, width)
    {
        let height = image.size().map_or(width * 0.5, |[w, h]| {
            (width * h as f32 / w.max(1) as f32).clamp(1., 380.)
        });
        pane = pane.child(
            el().w_full()
                .h(height)
                .pixels_fit(image.pixels(), SurfaceFit::Fit),
        );
    }
    if history.is_none() && !detail.hidden && !detail.markdown.is_empty() {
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
    if !detail.metadata.is_empty() {
        pane = pane.child(el().w_full().h(1.).fill(Color::WHITE.alpha(0.1)));
        let mut grid = col().w_full().gap(16.);
        if history.is_some() {
            grid = grid.gap(12.);
        }
        for (key, value) in &detail.metadata {
            let app = if key.as_ref() == "Source" {
                history.and_then(|hit| source_app(s, &hit.data))
            } else {
                None
            };
            let value = app.as_ref().map_or(value.as_ref(), |app| app.name.as_str());
            let value = text(value)
                .font(type_::LABEL)
                .color(Color::WHITE)
                .grow(1.)
                .min_w(0.);
            let parent = history.is_some() && key.as_ref() == "Parent folder";
            let field = row()
                .gap(if compact { 8. } else { 12. })
                .w_full()
                .child(
                    text(key)
                        .font(type_::LABEL)
                        .color(Color::srgb(theme::TEXT_MUTED))
                        .truncate_fade()
                        .w(if compact { 80. } else { 96. }),
                )
                .child(if parent {
                    value.truncate_middle()
                } else {
                    value.wrap_anywhere()
                });
            grid = grid.child(if parent { field.h(16.) } else { field });
        }
        // Reserve only the private row; other fields may wrap at narrow widths.
        if history
            .is_some_and(|hit| matches!(hit.data.sensitive.as_deref(), Some("File path" | "Files")))
            && !detail
                .metadata
                .iter()
                .any(|(key, _)| key.as_ref() == "Parent folder")
        {
            grid = grid.child(el().h(16.));
        }
        pane = pane.child(grid);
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
                .font(rune::TextStyle::new((side * 0.51).min(46.), 400.))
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
                .radius(12.)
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
            .child(row().px(20.).h(34.).center_y().child(muted(header)))
            .child(line)
    } else {
        line
    }
}
