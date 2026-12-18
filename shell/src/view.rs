use crate::Shell;
use launcher_core::{Accessory, Icon, Item, Query};
use rune::{
    Color, Cx, El, Key, KeyEvent, ScrollSpec, SurfaceFit, Tx, col, el, row, spacer, text,
    text_input, tok::type_,
};

const RESULT_HEIGHT: f32 = 44.;

fn key(s: &mut Shell, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.shortcut(ev, tx) {
        match ev.key {
            Key::Up | Key::Down => s.list.step(ev.key == Key::Down),
            Key::Escape => {
                if s.list.action.take().is_none() {
                    s.hide(tx)
                }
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
        .color(Color::srgb(0xa4aab7))
        .truncate_fade()
}

fn icon(s: &Shell, item: &Item) -> El {
    let image = s.icons.as_ref().and_then(|cache| match &item.icon {
        Icon::App(path) => Some(cache.app_icon_scaled(path, 28., 2.)),
        Icon::Themed(name) => Some(cache.themed_icon(&[name], None, 28., 2.)),
        Icon::File(path) => Some(cache.file_scaled(path, 28., 2.)),
        _ => None,
    });
    if let Some(image) = image.filter(|i| i.size().is_some()) {
        return el()
            .size(28., 28.)
            .pixels_fit(image.pixels(), SurfaceFit::Fit);
    }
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
    let item = &s.list.hits[i].data;
    let mut line = row()
        .h(RESULT_HEIGHT)
        .w_full()
        .center_y()
        .gap(12.)
        .px(12.)
        .radius(8.)
        .fill(if s.list.index == i {
            Color::srgb(0x344766)
        } else {
            Color::TRANSPARENT
        })
        .child(icon(s, item))
        .child(
            text(item.title.clone())
                .font(type_::BODY)
                .color(Color::WHITE)
                .truncate_fade(),
        );
    if let Some(sub) = &item.subtitle {
        line = line.child(muted(sub))
    }
    line = line.child(spacer());
    for accessory in &item.accessories {
        line = line.child(match accessory {
            Accessory::Text(t) => muted(t),
            Accessory::Tag(t) => row()
                .px(7.)
                .radius(5.)
                .fill(Color::WHITE.alpha(0.08))
                .child(muted(t)),
        })
    }
    line.on_press(move |s: &mut Shell, tx: &mut Tx| {
        s.list.index = i;
        s.list.action = None;
        s.execute(0, tx)
    })
}

fn actions(item: &Item, selected: usize) -> El {
    let mut list = col()
        .key("actions")
        .pin(None, None, Some(12.), Some(50.))
        .w(310.)
        .max_h(360.)
        .padding(8.)
        .radius(12.)
        .fill(Color::srgb(0x282c35))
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
                    Color::srgb(0x405577)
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
                .on_press(move |s: &mut Shell, tx: &mut Tx| s.execute(i, tx)),
        );
    }
    list
}

/// The editor retains keyboard focus while either list is navigated.
pub(crate) fn panel(s: &Shell, _: &mut Cx<Shell>) -> El {
    let empty = Query::new(&s.input.text).is_empty();
    let field = text_input(&s.input, type_::TITLE.lh(28.))
        .key("query")
        .label("Search applications")
        .single_line()
        .grow(1.)
        .color(Color::WHITE)
        .placeholder("Search applications…", Color::srgb(0x979dab))
        .on_edit(|s: &mut Shell| &mut s.input)
        .on_input_key(key)
        .on_input_change(Shell::changed)
        .on_submit(Shell::submit);
    let divider = || el().w_full().h(1.).fill(Color::WHITE.alpha(0.10));
    let mut panel = col()
        .key("panel")
        .w_full()
        .h_full()
        .radius(16.)
        .clip_rounded(16.)
        .fill(Color::srgb(0x1b1e25))
        .border(1., Color::WHITE.alpha(0.16))
        .child(
            row()
                .h(60.)
                .px(22.)
                .center_y()
                .child(field)
                .child(muted("Esc")),
        )
        .child(divider());
    let mut footer = row().h(42.).px(20.).center_y().gap(16.);
    if let Some(hit) = s.list.selected() {
        panel = panel.child(
            col().padding(8.).grow(1.).min_h(0.).child(
                col()
                    .key("viewport")
                    .w_full()
                    .grow(1.)
                    .min_h(0.)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        col()
                            .w_full()
                            .growth(rune::GrowthSpec::default())
                            .virtual_rows(
                                s.list.hits.len(),
                                RESULT_HEIGHT,
                                |_: &Shell, i| format!("hit-{i}").into(),
                                result,
                            ),
                    ),
            ),
        );
        footer = footer
            .child(muted(if empty { "Recently used" } else { "Results" }))
            .child(spacer())
            .child(muted(format!(
                "{}   Enter",
                hit.data.actions.primary().title
            )))
            .child(
                muted("Actions   Cmd+K").on_press(|s: &mut Shell, tx: &mut Tx| {
                    s.list.toggle();
                    tx.focus("query", false)
                }),
            );
        if let Some(i) = s.list.action {
            panel = panel.child(actions(&hit.data, i))
        }
    } else {
        panel = panel.child(col().grow(1.).center().child(muted(if empty {
            "Type to find an application"
        } else {
            "No matches"
        })));
    }
    panel = panel.child(divider()).child(footer);
    if let Some(hud) = &s.hud {
        let toast = row()
            .h(40.)
            .px(18.)
            .center_y()
            .radius(10.)
            .fill(Color::srgb(0x39465a))
            .child(
                text(hud.message.clone())
                    .font(type_::BODY)
                    .color(Color::WHITE),
            );
        panel = panel.child(toast.pin(Some(16.), None, None, Some(52.)))
    }
    panel
}
