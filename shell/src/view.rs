use crate::{
    Shell,
    navigation::{CachedDetail, Grid, Layout},
    theme,
};
use rune::{
    Color, Cx, El, Key, KeyEvent, ScrollSpec, SurfaceFit, Tx, col, el, row, spacer, text,
    text_input, tok::type_,
};
use rune_kit::{CodeView, Kit};
use sigil_core::{Accessory, Icon, ImageSrc, Item, Query};

const RESULT_HEIGHT: f32 = 44.;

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
        match ev.key {
            Key::Enter
                if ev.mods == Default::default()
                    && s.stack.last().is_some_and(|f| f.view.multiline_query())
                    && s.input.preedit().is_none() =>
            {
                s.submit(tx)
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
            Key::Backspace if s.input.text.is_empty() && !s.stack.is_empty() => {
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
    let image = s.icons.as_ref().and_then(|cache| match &item.icon {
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

fn result(s: &Shell, i: usize) -> El {
    let line = item_row(s, i);
    if let Some(header) = s.stack.last().and_then(|f| f.headers.get(&i)) {
        col()
            .w_full()
            .child(row().px(12.).h(30.).center_y().child(muted(header)))
            .child(line)
    } else {
        line
    }
}
fn item_row(s: &Shell, i: usize) -> El {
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
        .color(Color::WHITE)
        .truncate_fade();
    let mut info = row().center_y().gap(8.);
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
pub(crate) fn panel(s: &Shell, _: &mut Cx<Shell>) -> El {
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
        .child(divider());
    let mut footer = row().h(42.).px(20.).center_y().gap(16.);
    if s.streamer {
        footer = footer.child(
            row()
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
            footer = footer.child(muted("Tab   Next field"));
        }
        footer = footer.child(spacer()).child(
            row()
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
        footer = footer.child(muted("Esc   Back"));
    } else if let Some(hit) = s.list.selected() {
        let title = if let Layout::Grid(grid) = s.layout() {
            panel = panel.child(with_preview(
                s,
                col().min_h(0.).child(viewport(
                    grid.rows.len(),
                    cell_size(s, grid),
                    "grid",
                    grid_row,
                )),
                376.,
            ));
            Some(hit.data.title.as_str())
        } else {
            panel = panel.child(results(s));
            title
        };
        footer = footer
            .child(muted(title.unwrap_or(if empty {
                "Suggestions"
            } else {
                "Results"
            })))
            .child(spacer());
        if let Some(args) = &s.inline_args {
            footer = footer.child(muted(match args.focus {
                crate::inline_args::Focus::Query => "Tab   Arguments",
                crate::inline_args::Focus::Arg(_) => "Tab   Next",
            }));
        }
        footer = footer
            .child(muted(format!(
                "{}   Enter",
                hit.data.actions.primary().title
            )))
            .child(muted("Actions   Cmd+K").on_press(Shell::toggle_actions));
        if let Some(i) = s.list.action {
            panel = panel.child(actions(&hit.data, i))
        }
    } else {
        panel = panel.child(
            col()
                .grow(1.)
                .center()
                .child(muted(if frame.is_some() && empty {
                    "No items"
                } else if empty {
                    "Type to find an application"
                } else {
                    "No matches"
                })),
        );
    }
    panel = panel.child(divider()).child(footer);
    if let Some(popup) = crate::inline_args::render_dropdown_popup(s) {
        panel = panel.child(popup);
    }
    if let Some(hud) = &s.hud {
        let toast = row()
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
    let multiline = !static_header && frame.is_some_and(|f| f.view.multiline_query());
    let line_height = if multiline { 20. } else { 28. };
    let field = text_input(&s.input, type_::TITLE.lh(line_height))
        .key("query")
        .label(prompt.clone())
        .read_only(static_header)
        .color(Color::WHITE)
        .placeholder(prompt, Color::srgb(theme::PLACEHOLDER))
        .on_edit(|s: &mut Shell| &mut s.input)
        .on_focus_change(|s: &mut Shell, focused, _| {
            if focused && s.stack.is_empty() {
                s.query_focused();
            }
        })
        .on_input_key(key)
        .on_input_change(Shell::changed)
        .on_submit(Shell::submit);
    let field = if multiline {
        col()
            .key("query-scroll")
            .grow(1.)
            .max_h(6. * line_height)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(field.w_full().min_h(line_height))
    } else {
        let field = field.single_line().grow(1.);
        if static_header {
            field.caret_color(Color::TRANSPARENT)
        } else {
            field
        }
    };
    let header = row().px(22.);
    let header = if multiline {
        header.py((60. - line_height) / 2.)
    } else {
        header.h(60.).center_y()
    };
    let label = |text: String| {
        if multiline {
            row().h(line_height).center_y().child(muted(text))
        } else {
            muted(text)
        }
    };
    if let Some(pills) = crate::inline_args::render_pills(s) {
        return header
            .gap(10.)
            .child(field.min_w(72.))
            .child(pills)
            .child(label("Esc".into()));
    }
    header
        .child(if let Some(title) = title {
            let group = row().gap(14.).grow(1.).min_w(0.);
            let group = if multiline { group } else { group.center_y() };
            group
                .child(
                    label(format!("‹  {title}")).on_press(|s: &mut Shell, tx: &mut Tx| {
                        s.pop(tx);
                    }),
                )
                .child(
                    if matches!(s.layout(),Layout::Form(fields) if !fields.edits.is_empty()) {
                        spacer()
                    } else {
                        field.min_w(120.)
                    },
                )
        } else {
            field
        })
        .child(label("Esc".into()))
}
fn results(s: &Shell) -> El {
    let list = col().padding(8.).min_h(0.).child(viewport(
        s.list.hits.len(),
        RESULT_HEIGHT,
        "hit",
        result,
    ));
    with_preview(s, list, 288.)
}
fn with_preview(s: &Shell, list: El, width: f32) -> El {
    if let Some(detail) = s.stack.last().and_then(|f| f.preview.as_ref()) {
        row()
            .w_full()
            .grow(1.)
            .min_h(0.)
            .child(list.w(width))
            .child(el().w(1.).h_full().fill(Color::WHITE.alpha(0.1)))
            .child(detail_pane(s, detail))
    } else {
        list.grow(1.)
    }
}
fn detail_pane(s: &Shell, detail: &CachedDetail) -> El {
    let mut pane = col()
        .key("detail")
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .padding(22.)
        .gap(16.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let width = if matches!(s.layout(), Layout::Detail(_)) {
        674.
    } else if matches!(s.layout(), Layout::Grid(_)) {
        297.
    } else {
        385.
    };
    if let Some(source) = &detail.image
        && let Some(image) = image_source(s, source, width)
    {
        // Keep pending pixels mounted so the cache can complete the decode and wake Rune.
        let height = image.size().map_or(width * 0.5, |[w, h]| {
            (width * h as f32 / w.max(1) as f32).clamp(1., 380.)
        });
        pane = pane.child(
            el().w_full()
                .h(height)
                .pixels_fit(image.pixels(), SurfaceFit::Fit),
        );
    }
    if !detail.markdown.is_empty() {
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
        for (key, value) in &detail.metadata {
            pane = pane.child(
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
                    .child(
                        text(value)
                            .font(type_::LABEL)
                            .color(Color::WHITE)
                            .grow(1.)
                            .min_w(0.)
                            .wrap_anywhere(),
                    ),
            );
        }
    }
    pane
}

fn cell_size(s: &Shell, grid: &Grid) -> f32 {
    let width = if s.stack.last().is_some_and(|f| f.preview.is_some()) {
        354.
    } else {
        696.
    };
    (width / grid.columns as f32).min(104.)
}
fn viewport(count: usize, height: f32, prefix: &'static str, build: fn(&Shell, usize) -> El) -> El {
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
