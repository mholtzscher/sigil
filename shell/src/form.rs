//! Keep editor state by field ID while the plugin owns values and errors.
use crate::{Shell, navigation::Layout, theme::Theme};
use rune::{
    Color, El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, auto_grow, col, row, text, text_input,
    tok::type_,
};
use sigil_core::{FieldKind, Form};

/// Current snapshot and editing state in keyboard traversal order.
pub(crate) struct Fields {
    pub form: Form,
    pub edits: Vec<TextEdit>,
    pub active: usize,
}
impl Fields {
    /// Preserve caret positions when the view accepts the edit unchanged.
    pub fn sync(form: Form, old: Layout, streamer: bool) -> Self {
        let mut previous = std::collections::HashMap::new();
        let mut active = 0;
        if let Layout::Form(fields) = old {
            active = fields.active.min(form.fields.len().saturating_sub(1));
            previous.extend(
                fields
                    .form
                    .fields
                    .into_iter()
                    .map(|f| f.id)
                    .zip(fields.edits),
            );
        }
        let edits = form
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let display = match &f.kind {
                    FieldKind::Dropdown(options) => options
                        .iter()
                        .find(|(v, _)| v == &f.value)
                        .map_or("", |(_, label)| label),
                    _ => &f.value,
                };
                let mut edit = previous
                    .remove(f.id)
                    .filter(|e| e.text == display)
                    .unwrap_or_else(|| TextEdit::new(display));
                let multiline = matches!(f.kind, FieldKind::Multiline);
                edit.set_secure(matches!(f.kind, FieldKind::Password) || (streamer && multiline));
                edit.set_single_line(!multiline);
                edit.set_return_inserts_newline(multiline);
                if multiline {
                    // Plugin values are live content, not a pristine secret placeholder:
                    // masking must not make the first keystroke replace the whole text.
                    edit.mark_edited();
                }
                edit.focused = i == active;
                edit
            })
            .collect();
        Self {
            form,
            edits,
            active,
        }
    }
}
impl Shell {
    fn fields_mut(&mut self) -> Option<&mut Fields> {
        match &mut self.stack.last_mut()?.layout {
            Layout::Form(f) => Some(f),
            _ => None,
        }
    }
    /// Move both the model and native keyboard focus.
    pub fn focus_field(&mut self, i: usize, tx: &mut Tx) {
        let Some(fields) = self.fields_mut() else {
            return;
        };
        if i >= fields.edits.len() {
            return;
        }
        fields.active = i;
        for (j, e) in fields.edits.iter_mut().enumerate() {
            e.focused = i == j;
        }
        let key = format!("field-{i}");
        tx.focus_when_shown(key.clone(), false);
        tx.scroll_into_view(key);
    }
    fn field_change(&mut self, i: usize, value: String) {
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        let Layout::Form(fields) = &mut frame.layout else {
            return;
        };
        let Some(field) = fields.form.fields.get(i) else {
            return;
        };
        fields.active = i;
        frame.view.set_field(field.id, value);
        self.refresh_view();
    }
    fn cycle(&mut self, i: usize, right: bool) {
        let Layout::Form(fields) = self.layout() else {
            return;
        };
        let Some(field) = fields.form.fields.get(i) else {
            return;
        };
        let FieldKind::Dropdown(options) = &field.kind else {
            return;
        };
        let n = options.len();
        if n == 0 {
            return;
        }
        let next = match options.iter().position(|(v, _)| v == &field.value) {
            Some(j) if right => (j + 1) % n,
            Some(j) => (j + n - 1) % n,
            None if right => 0,
            None => n - 1,
        };
        self.field_change(i, options[next].0.clone());
    }
    /// Apply validation before routing the submission through the common executor.
    pub fn submit_form(&mut self, tx: &mut Tx) {
        if !matches!(self.layout(), Layout::Form(_)) {
            return;
        }
        self.begin_action();
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        let plugin = frame.host.plugin();
        let outcome = frame.view.submit(&frame.host);
        self.refresh_view();
        if let Layout::Form(fields) = self.layout()
            && let Some(i) = fields.form.fields.iter().position(|f| f.error.is_some())
        {
            self.focus_field(i, tx);
        }
        self.finish(plugin, outcome, tx);
    }
    /// Let Rune handle ordinary text editing and intercept form navigation.
    pub fn form_key(&mut self, i: usize, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Layout::Form(fields) = self.layout() else {
            return false;
        };
        let n = fields.edits.len();
        let multiline = fields
            .form
            .fields
            .get(i)
            .is_some_and(|f| matches!(f.kind, FieldKind::Multiline));
        // An IME composition owns Enter and Escape; let Rune confirm or cancel it.
        if multiline
            && fields.edits.get(i).is_some_and(|e| e.is_composing())
            && matches!(event.key, Key::Enter | Key::Escape)
        {
            return false;
        }
        match event.key {
            Key::Escape => {
                self.pop(tx);
            }
            Key::Tab if n > 0 => self.focus_field(
                if event.mods.shift {
                    (i + n - 1) % n
                } else {
                    (i + 1) % n
                },
                tx,
            ),
            Key::Enter if event.mods.cmd => self.submit_form(tx),
            // Rune inserts the newline (plain or Shift+Return) and syncs it back.
            Key::Enter if multiline => return false,
            Key::Enter if i + 1 >= n => self.submit_form(tx),
            Key::Enter => self.focus_field(i + 1, tx),
            Key::Left | Key::Right
                if fields
                    .form
                    .fields
                    .get(i)
                    .is_some_and(|f| matches!(f.kind, FieldKind::Dropdown(_))) =>
            {
                self.cycle(i, event.key == Key::Right)
            }
            _ => return false,
        }
        true
    }
}
/// Scrollable field controls and inline validation messages.
pub(crate) fn body(theme: &Theme, fields: &Fields) -> El {
    let colors = &theme.colors;
    let mut body = col()
        .key("viewport")
        .grow(1.)
        .min_h(0.)
        .w_full()
        .padding(26.)
        .gap(20.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if fields.edits.is_empty() {
        return body.center().child(
            text(format!("{}?", fields.form.submit_title))
                .font(type_::TITLE)
                .color(Color::srgb(colors.text_strong)),
        );
    }
    for (i, (f, edit)) in fields.form.fields.iter().zip(&fields.edits).enumerate() {
        let picker = matches!(f.kind, FieldKind::Dropdown(_));
        let multiline = matches!(f.kind, FieldKind::Multiline);
        let mut input = text_input(edit, type_::BODY.lh(24.))
            .key(format!("field-{i}"))
            .label(f.label.clone());
        input = if multiline {
            input.return_inserts_newline(true).w_full()
        } else {
            input.single_line().grow(1.)
        };
        let input = input
            .read_only(picker)
            .color(Color::srgb(colors.text_strong))
            .selection_color(Color::srgb(colors.text_selection))
            .placeholder(f.placeholder.clone(), Color::srgb(colors.placeholder))
            .on_edit_opt(move |s: &mut Shell| s.fields_mut()?.edits.get_mut(i))
            .on_input_key(move |s: &mut Shell, ev, tx| s.form_key(i, ev, tx))
            .on_input_change(move |s: &mut Shell, _| {
                if let Layout::Form(fields) = s.layout()
                    && let Some(edit) = fields.edits.get(i)
                {
                    s.field_change(i, edit.text.clone());
                }
            });
        let border = if f.error.is_some() {
            colors.error_border
        } else if edit.focused {
            colors.accent
        } else {
            colors.field_border
        };
        let mut control = row()
            .w_full()
            .px(13.)
            .radius(theme.row_radius)
            .fill(Color::srgb(colors.field))
            .border(1., Color::srgb(border));
        control = if multiline {
            control.py(10.).child(auto_grow(input, 4, 7))
        } else {
            control.h(44.).center_y().child(input)
        };
        if picker {
            for (right, label) in [(false, "‹"), (true, "›")] {
                control = control.child(
                    text(label)
                        .font(type_::TITLE)
                        .color(Color::srgb(colors.text_strong))
                        .w(26.)
                        .on_press(move |s: &mut Shell, tx: &mut Tx| {
                            s.focus_field(i, tx);
                            s.cycle(i, right);
                        }),
                );
            }
        }
        let mut group = col()
            .w_full()
            .gap(7.)
            .child(
                text(f.label.clone())
                    .font(type_::BODY)
                    .color(Color::srgb(colors.text_strong)),
            )
            .child(control);
        if let Some(error) = &f.error {
            group = group.child(
                text(error.clone())
                    .font(type_::LABEL)
                    .color(Color::srgb(colors.error))
                    .wrap_anywhere(),
            );
        }
        body = body.child(group);
    }
    body
}
