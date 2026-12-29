//! Root command argument editors live only for the selected item and schema.
use crate::{Shell, theme::Theme};
use rune::{
    Color, El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, row, text, text_input, tok::type_,
};
use sigil_core::{Argument, FieldKind, ItemRef};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Query,
    Arg(usize),
}

pub(crate) struct ArgField {
    pub spec: Argument,
    pub edit: TextEdit,
    pub selected: Option<usize>,
    pub error: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DropdownPopup {
    pub arg: usize,
    /// Highlighted row in the popup. For optional dropdowns, `0` is `"None"` and `1..=len` map to `options[i - 1]`.
    pub highlight: usize,
}

pub(crate) struct InlineArgs {
    pub item: ItemRef,
    pub fields: Vec<ArgField>,
    pub focus: Focus,
    pub popup: Option<DropdownPopup>,
}

impl ArgField {
    fn new(spec: &Argument) -> Self {
        let (selected, label) = match &spec.kind {
            FieldKind::Dropdown(options) if !spec.optional && !options.is_empty() => {
                (Some(0), options[0].1.as_str())
            }
            _ => (None, ""),
        };
        let mut edit = TextEdit::new(label);
        if matches!(spec.kind, FieldKind::Password) {
            edit.set_secure(true);
        }
        Self {
            spec: spec.clone(),
            edit,
            selected,
            error: false,
        }
    }

    fn options(&self) -> Option<&[(String, String)]> {
        match &self.spec.kind {
            FieldKind::Dropdown(options) => Some(options),
            _ => None,
        }
    }

    fn value(&self) -> &str {
        match self.options() {
            Some(options) => self
                .selected
                .and_then(|i| options.get(i))
                .map_or("", |o| &o.0),
            None => &self.edit.text,
        }
    }

    fn popup_len(&self) -> usize {
        self.options()
            .map_or(0, |options| options.len() + usize::from(self.spec.optional))
    }

    fn selected_row(&self) -> Option<usize> {
        if self.popup_len() == 0 {
            return None;
        }
        Some(
            self.selected
                .map_or(0, |i| i + usize::from(self.spec.optional)),
        )
    }

    fn step(&self, row: usize, forward: bool) -> usize {
        let n = self.popup_len();
        if n == 0 {
            return row;
        }
        if forward {
            (row + 1) % n
        } else {
            (row + n - 1) % n
        }
    }

    fn pick(&mut self, row: usize) {
        if row >= self.popup_len() {
            return;
        }
        self.selected = row.checked_sub(usize::from(self.spec.optional));
        let label = self
            .selected
            .and_then(|i| self.options()?.get(i))
            .map_or("", |o| o.1.as_str());
        let mut edit = TextEdit::new(label);
        edit.focused = self.edit.focused;
        self.edit = edit;
        self.error = false;
    }
}

fn press_dropdown_pill(s: &mut Shell, i: usize, tx: &mut Tx) {
    s.list.action = None;
    if let Some(a) = &mut s.inline_args
        && a.popup.is_some_and(|p| p.arg == i)
    {
        a.popup = None;
    } else {
        s.focus_inline_arg(i, tx);
    }
}

impl Shell {
    pub fn sync_inline_args(&mut self, tx: Option<&mut Tx>) {
        let hit = self
            .list
            .selected()
            .filter(|h| self.stack.is_empty() && !h.data.arguments.is_empty());
        if let (Some(h), Some(a)) = (hit, &self.inline_args)
            && a.item == h.item
            && a.fields.iter().map(|f| &f.spec).eq(&h.data.arguments)
        {
            return;
        }
        let restore = self
            .inline_args
            .as_ref()
            .is_some_and(|a| a.focus != Focus::Query);
        self.inline_args = hit.map(|h| InlineArgs {
            item: h.item.clone(),
            fields: h.data.arguments.iter().map(ArgField::new).collect(),
            focus: Focus::Query,
            popup: None,
        });
        if restore {
            self.input.focused = true;
            if let Some(tx) = tx {
                tx.focus_when_shown("query", false);
            }
        }
    }
    pub fn toggle_actions(&mut self, tx: &mut Tx) {
        if self.stack.is_empty() {
            self.calendar_interacted = true;
        }
        self.cancel_preview_reveal();
        // A pending edit leaves calendar hits stale; never open (or keep) its picker then.
        let stale_calendar = !self.is_search_current()
            && self
                .list
                .selected()
                .is_some_and(|hit| hit.item.plugin == sigil_calendar::ID);
        if stale_calendar {
            self.list.action = None;
        } else {
            self.list.toggle();
        }
        if self.stack.is_empty() {
            self.focus_root_query(false, tx);
        } else {
            self.focus_active(tx);
        }
    }
    pub fn focus_inline_arg(&mut self, index: usize, tx: &mut Tx) {
        if self.list.action.is_some() {
            return;
        }
        let Some(a) = &mut self.inline_args else {
            return;
        };
        let Some(field) = a.fields.get(index) else {
            return;
        };
        self.input.focused = false;
        a.focus = Focus::Arg(index);
        a.popup = field.selected_row().map(|highlight| DropdownPopup {
            arg: index,
            highlight,
        });
        for (j, f) in a.fields.iter_mut().enumerate() {
            f.edit.focused = j == index;
        }
        tx.focus_when_shown(format!("inline-arg-{index}"), false);
        if let Some(p) = a.popup {
            tx.scroll_into_view(format!("inline-option-{}", p.highlight));
        }
    }
    pub fn query_focused(&mut self) {
        self.input.focused = true;
        if let Some(a) = &mut self.inline_args {
            a.focus = Focus::Query;
            a.popup = None;
            for f in &mut a.fields {
                f.edit.focused = false;
            }
        }
    }
    pub fn focus_root_query(&mut self, clear_args: bool, tx: &mut Tx) {
        if clear_args {
            self.inline_args = None;
            self.sync_inline_args(None);
        }
        self.query_focused();
        tx.focus_when_shown("query", false);
    }
    pub fn try_take_inline_args(&mut self, tx: &mut Tx) -> Option<Vec<String>> {
        self.sync_inline_args(None);
        let Some(a) = &mut self.inline_args else {
            return Some(vec![]);
        };
        for f in &mut a.fields {
            f.error = !f.spec.optional && f.value().is_empty();
        }
        if let Some(i) = a.fields.iter().position(|f| f.error) {
            self.focus_inline_arg(i, tx);
            return None;
        }
        let values = a.fields.iter().map(|f| f.value().to_owned()).collect();
        self.focus_root_query(true, tx);
        Some(values)
    }
    pub fn inline_arg_key(&mut self, i: usize, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if self.shortcut(ev, tx) {
            self.scroll(tx);
            return true;
        }
        if self.list.action.is_some() {
            match ev.key {
                Key::Up | Key::Down => {
                    self.list.step(ev.key == Key::Down);
                    self.scroll(tx);
                }
                Key::Escape => self.list.action = None,
                Key::Enter => self.submit(tx),
                // Consume unhandled keys so Rune cannot move focus or edit behind the menu.
                _ => {}
            }
            return true;
        }
        let Some(a) = &mut self.inline_args else {
            return false;
        };
        let n = a.fields.len();
        let Some(f) = a.fields.get_mut(i) else {
            return false;
        };
        if let Some(p) = &mut a.popup
            && p.arg == i
        {
            match &ev.key {
                Key::Up | Key::Down => {
                    p.highlight = f.step(p.highlight, ev.key == Key::Down);
                    tx.scroll_into_view(format!("inline-option-{}", p.highlight));
                }
                Key::Enter | Key::Tab => {
                    f.pick(p.highlight);
                    a.popup = None;
                }
                Key::Escape | Key::Backspace => a.popup = None,
                Key::Text(t) if t == " " => a.popup = None,
                _ => return false,
            }
            if !matches!(ev.key, Key::Tab | Key::Backspace) {
                return true;
            }
        }
        match &ev.key {
            Key::Backspace if f.spec.optional && f.selected.is_some() => f.pick(0),
            Key::Backspace
                if f.options().is_none()
                    && (!f.edit.text.is_empty() || f.edit.preedit().is_some()) =>
            {
                return false;
            }
            Key::Tab | Key::Backspace => {
                let next = if ev.mods.shift || ev.key == Key::Backspace {
                    i.checked_sub(1)
                } else {
                    (i + 1 < n).then_some(i + 1)
                };
                if let Some(j) = next {
                    self.focus_inline_arg(j, tx);
                } else {
                    self.focus_root_query(false, tx);
                }
            }
            Key::Escape => self.focus_root_query(true, tx),
            Key::Enter if ev.mods == Default::default() && f.edit.preedit().is_none() => {
                self.submit(tx)
            }
            Key::Up | Key::Down => {
                self.list.step(ev.key == Key::Down);
                self.sync_inline_args(Some(tx));
                self.scroll(tx);
            }
            Key::Left | Key::Right => {
                let Some(row) = f.selected_row() else {
                    return false;
                };
                f.pick(f.step(row, ev.key == Key::Right));
            }
            Key::Text(t) if t == " " && f.selected_row().is_some() => self.focus_inline_arg(i, tx),
            _ => return false,
        }
        true
    }
}

fn width(n: usize) -> f32 {
    if n >= 3 { 112. } else { 140. }
}

/// Header metrics for the inline-arg pills at a given panel width. Wide
/// windows keep the original metrics; narrow ones shrink the pills first,
/// then the header inset/gaps and the query minimum, so the query field
/// and the Esc hint always fit.
pub(crate) struct HeaderLayout {
    pub(crate) pill_width: f32,
    pub(crate) pill_gap: f32,
    pub(crate) header_px: f32,
    pub(crate) header_gap: f32,
    pub(crate) field_min: f32,
    pub(crate) esc_width: f32,
}

pub(crate) fn pill_layout(theme: &Theme, n: usize, panel_width: f32) -> HeaderLayout {
    let esc_width = if theme.id == crate::theme::ThemeId::Classic {
        22.
    } else {
        40.
    };
    let normal = width(n);
    for (header_px, header_gap, pill_gap, field_min) in [(22., 10., 8., 72.), (12., 6., 6., 48.)] {
        let available = panel_width
            - 2. * header_px
            - field_min
            - 2. * header_gap
            - esc_width
            - (n.saturating_sub(1) as f32) * pill_gap;
        let pill_width = available / (n.max(1) as f32);
        if pill_width >= 80. {
            return HeaderLayout {
                pill_width: pill_width.min(normal),
                pill_gap,
                header_px,
                header_gap,
                field_min,
                esc_width,
            };
        }
    }
    let available = panel_width - 24. - 48. - 12. - esc_width - (n.saturating_sub(1) as f32) * 6.;
    HeaderLayout {
        pill_width: (available / (n.max(1) as f32)).clamp(56., normal),
        pill_gap: 6.,
        header_px: 12.,
        header_gap: 6.,
        field_min: 48.,
        esc_width,
    }
}

pub(crate) fn render_pills(s: &Shell, panel_width: f32) -> Option<El> {
    let theme = s.appearance.theme.theme();
    let colors = &theme.colors;
    let args = s.inline_args.as_ref()?;
    let layout = pill_layout(theme, args.fields.len(), panel_width);
    let mut pills = row().gap(layout.pill_gap).min_w(0.);
    for (i, f) in args.fields.iter().enumerate() {
        let edit = &f.edit;
        let dropdown = matches!(f.spec.kind, FieldKind::Dropdown(_));
        let border = if f.error {
            colors.error_border
        } else if edit.focused {
            colors.accent
        } else {
            colors.field_border
        };
        let input = text_input(edit, type_::BODY.lh(20.))
            .key(format!("inline-arg-{i}"))
            .label(f.spec.placeholder.clone())
            .single_line()
            .read_only(dropdown)
            .grow(1.)
            .min_w(0.)
            .color(Color::srgb(colors.text_strong))
            .selection_color(Color::srgb(colors.text_selection))
            .placeholder(f.spec.placeholder.clone(), Color::srgb(colors.placeholder))
            .on_edit_opt(move |s: &mut Shell| {
                Some(&mut s.inline_args.as_mut()?.fields.get_mut(i)?.edit)
            })
            .on_input_press(move |s: &mut Shell, _, tx| {
                if dropdown {
                    press_dropdown_pill(s, i, tx);
                } else {
                    s.list.action = None;
                }
                dropdown
            })
            .on_input_key(move |s: &mut Shell, ev, tx| s.inline_arg_key(i, ev, tx))
            .on_focus_change(move |s: &mut Shell, focused, tx| {
                let Some(a) = &mut s.inline_args else {
                    return;
                };
                if !focused && a.popup.is_some_and(|p| p.arg == i) {
                    a.popup = None;
                } else if focused && a.focus != Focus::Arg(i) {
                    s.focus_inline_arg(i, tx);
                }
            })
            .on_input_change(move |s: &mut Shell, _| {
                if let Some(f) = s.inline_args.as_mut().and_then(|a| a.fields.get_mut(i)) {
                    f.error = false;
                }
            });
        let input = if dropdown {
            input.caret_color(Color::TRANSPARENT)
        } else {
            input
        };
        let mut pill = row()
            .w(layout.pill_width)
            .min_w(0.)
            .h(34.)
            .px(10.)
            .radius((theme.row_radius - 1.).max(0.))
            .center_y()
            .fill(Color::srgb(colors.field))
            .border(1., Color::srgb(border))
            .child(input)
            .preserve_focus_on_press(dropdown)
            .on_press(move |s: &mut Shell, tx: &mut Tx| {
                if dropdown {
                    press_dropdown_pill(s, i, tx);
                } else {
                    s.list.action = None;
                    s.focus_inline_arg(i, tx);
                }
            });
        if dropdown {
            let chevron = s
                .icons
                .as_ref()
                .and_then(|cache| {
                    s.symbols
                        .chevron(cache, s.appearance.theme, s.workers.fixture)
                })
                .unwrap_or_else(|| {
                    text("v")
                        .font(type_::LABEL)
                        .color(Color::srgb(colors.text_muted))
                });
            pill = pill.child(chevron);
        }
        pills = pills.child(pill);
    }
    Some(pills)
}

pub(crate) fn render_dropdown_popup(s: &Shell, panel_width: f32) -> Option<El> {
    let theme = s.appearance.theme.theme();
    let colors = &theme.colors;
    if !s.stack.is_empty() || s.list.action.is_some() {
        return None;
    }
    let args = s.inline_args.as_ref()?;
    let DropdownPopup { arg, highlight } = args.popup?;
    let field = args.fields.get(arg)?;
    let options = field.options()?;
    let n = args.fields.len();
    // Header inset, Esc hint and gap, followed by the remaining pills,
    // using the same metrics the pills were actually laid out with.
    let layout = pill_layout(theme, n, panel_width);
    let right = layout.header_px
        + layout.esc_width
        + layout.header_gap
        + (n - arg - 1) as f32 * (layout.pill_width + layout.pill_gap);
    let mut popup = col()
        .key("inline-dropdown")
        .preserve_focus_on_press(true)
        .pin(None, Some(56.), Some(right), None)
        .w(220.)
        .max_h(240.)
        .padding(6.)
        .radius((theme.row_radius + 2.).max(0.))
        .fill(Color::srgb(colors.popover))
        .border(1., Color::srgb(colors.border))
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let labels = field
        .spec
        .optional
        .then_some("None")
        .into_iter()
        .chain(options.iter().map(|o| o.1.as_str()));
    for (i, label) in labels.enumerate() {
        let color = if i == highlight {
            Color::srgb(colors.on_selection)
        } else if Some(i) == field.selected_row() {
            Color::srgb(colors.accent_text)
        } else {
            Color::srgb(colors.text_strong)
        };
        let mut choice = row()
            .key(format!("inline-option-{i}"))
            .w_full()
            .h(34.)
            .px(10.)
            .radius(theme.key_radius)
            .center_y()
            .child(
                text(label.to_owned())
                    .font(type_::BODY)
                    .color(color)
                    .truncate_fade(),
            )
            .on_press(move |s: &mut Shell, tx: &mut Tx| {
                if let Some(a) = &mut s.inline_args
                    && let Some(f) = a.fields.get_mut(arg)
                {
                    f.pick(i);
                    a.popup = None;
                    tx.focus_when_shown(format!("inline-arg-{arg}"), false);
                }
            });
        if i == highlight {
            choice = choice.fill(Color::srgb(colors.popover_selection));
        }
        popup = popup.child(choice);
    }
    Some(popup)
}
