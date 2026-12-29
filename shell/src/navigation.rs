//! Each pushed view saves its parent's editor and selection. The active editor and
//! selection stay on Shell so all screens share the same key and action handlers.
use crate::{
    Shell,
    shell::{is_multiline_text, normalize_newlines},
    state::Selection,
    streamer,
};
use rune::{TextEdit, Tx};
use sigil_core::*;
use std::{collections::HashMap, mem, rc::Rc};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum InputSource {
    Clipboard,
    Pasted,
    Edited,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum QueryMode {
    #[default]
    Bar,
    Chip {
        source: InputSource,
    },
    Editor,
}

/// A live view and the parent state restored when it is popped.
pub(crate) struct Frame {
    pub(super) id: u64,
    generation: Option<u64>,
    pub host: Host,
    pub view: Box<dyn View>,
    parent_input: TextEdit,
    parent_query_mode: QueryMode,
    parent_list: Selection,
    pub headers: HashMap<usize, String>,
    pub layout: Layout,
    pub preview: Option<CachedDetail>,
    history: bool,
}

impl Frame {
    pub fn is_history(&self) -> bool {
        self.history
    }
}

impl Shell {
    /// Open a plugin command in the current panel.
    pub fn open_command(&mut self, cmd: CommandRef, tx: &mut Tx) -> bool {
        self.open_command_with_query(cmd, None, tx)
    }

    /// Open a plugin command, passing an explicit root query to this activation only.
    pub(crate) fn open_command_with_query(
        &mut self,
        cmd: CommandRef,
        query: Option<&Query>,
        tx: &mut Tx,
    ) -> bool {
        if cmd == crate::settings::COMMAND {
            self.open_settings(tx);
            return true;
        }
        if self.celebrate_command(&cmd, tx) {
            return true;
        }
        let opened = match query {
            Some(query) => self.registry.open_with_query(&cmd, query),
            None => self.registry.open(&cmd),
        };
        self.finish_command(cmd, opened, tx)
    }

    pub(super) fn finish_command(&mut self, cmd: CommandRef, opened: Opened, tx: &mut Tx) -> bool {
        let Opened {
            outcome,
            generation,
        } = opened;
        match outcome {
            Outcome::Push(view) => self.push_frame(cmd.plugin, generation, view, tx),
            Outcome::Done(effects) if effects.is_empty() => return false,
            done => self.finish(cmd.plugin, done, tx),
        }
        true
    }

    /// Suspend the parent without allowing a late root search to replace this view.
    pub fn push(&mut self, plugin: PluginId, view: Box<dyn View>, tx: &mut Tx) {
        // A child pushed by a view belongs to the same instance as its parent.
        let generation = self
            .stack
            .last()
            .filter(|frame| frame.host.plugin() == plugin)
            .map_or_else(
                || self.registry.replacement_generation(plugin),
                |frame| frame.generation,
            );
        self.push_frame(plugin, generation, view, tx);
    }
    pub(super) fn push_frame(
        &mut self,
        plugin: PluginId,
        generation: Option<u64>,
        view: Box<dyn View>,
        tx: &mut Tx,
    ) {
        self.cancel_preview_reveal();
        // Returning to this parent later must not revive a pending Pop.
        self.action_frame = None;
        self.next_frame_id += 1;
        self.cancel_search();
        self.inline_args = None;
        self.hud = None;
        self.list.action = None;
        let mut view = view;
        let mut query = view.initial_query();
        let parent_query_mode = mem::take(&mut self.query_mode);
        if view.multiline_query() && is_multiline_text(&query) {
            query = normalize_newlines(&query);
            self.query_mode = QueryMode::Chip {
                source: InputSource::Edited,
            };
        }
        if !query.is_empty() {
            view.set_query(&query);
        }
        let input = TextEdit::new(query);
        // History is a clipboard frame not pushed by a clipboard parent
        // (its message child shares the plugin); set before refresh_view.
        let history = plugin == PluginId("clipboard")
            && !self.stack.last().is_some_and(|f| f.host.plugin() == plugin);
        self.stack.push(Frame {
            id: self.next_frame_id,
            generation,
            host: self.registry.host(plugin),
            view,
            parent_query_mode,
            parent_input: mem::replace(&mut self.input, input),
            parent_list: mem::take(&mut self.list),
            headers: HashMap::new(),
            layout: Layout::List,
            preview: None,
            history,
        });
        self.set_query_mode(self.query_mode);
        if !self.take_view_query(tx) {
            self.refresh_view();
        }
        self.focus_active(tx);
        tx.scroll_to_y("viewport", 0.);
    }

    /// Discard the first retired frame and everything opened on top of it.
    /// Only that frame holds the editor and selection of the surviving parent.
    pub(super) fn pop_replaced(&mut self, tx: &mut Tx) -> bool {
        let Some(index) = self.stack.iter().position(|frame| {
            self.registry.replacement_generation(frame.host.plugin()) != frame.generation
        }) else {
            return false;
        };
        self.stack.truncate(index + 1);
        let hud = self.hud.take();
        self.pop(tx);
        self.hud = hud;
        true
    }

    /// Restore the entire parent editor, including its caret and query.
    pub fn pop(&mut self, tx: &mut Tx) -> bool {
        self.cancel_preview_reveal();
        let Some(frame) = self.stack.pop() else {
            return false;
        };
        self.input = frame.parent_input;
        self.set_query_mode(frame.parent_query_mode);
        self.list = frame.parent_list;
        self.hud = None;
        if let Some(parent) = self.stack.last_mut() {
            // Synchronous effects can restore a parent between polling and drawing.
            if parent.host.is_active() {
                parent.view.poll();
            }
            if !self.take_view_query(tx) {
                self.refresh_view();
            }
        } else {
            self.project_root();
            self.sync_inline_args(None);
            self.request();
        }
        self.scroll(tx);
        self.focus_active(tx);
        true
    }

    /// Consume only the active frame's replacement, including after a quiet poll.
    pub(super) fn take_view_query(&mut self, tx: &mut Tx) -> bool {
        let Some(frame) = self.stack.last_mut().filter(|f| f.host.is_active()) else {
            return false;
        };
        let Some(text) = frame.view.take_query() else {
            return false;
        };
        let mode = if frame.view.multiline_query() && is_multiline_text(&text) {
            QueryMode::Chip {
                source: InputSource::Clipboard,
            }
        } else {
            QueryMode::Bar
        };
        self.replace_query(text, mode);
        if mode == QueryMode::Bar {
            self.input.set_selection(0, self.input.text.len());
        }
        self.changed(tx);
        true
    }

    /// Reuse the root list model, scoping each key to the active view's plugin.
    pub fn refresh_view(&mut self) {
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        if !frame.host.is_active() {
            return;
        }
        let screen = frame.view.screen();
        // A filter can remove every private row. Keep its query protected until cleared.
        let sensitive = match &screen {
            Screen::List { sections } | Screen::Grid { sections, .. } => sections
                .iter()
                .flat_map(|section| &section.items)
                .any(|item| item.sensitive.is_some()),
            Screen::Detail(_) | Screen::Form(_) => false,
        };
        let secure = self.streamer
            && (frame.is_history()
                || sensitive
                || (self.input.is_secure() && !self.input.text.is_empty()));
        if secure != self.input.is_secure() {
            self.input.set_secure(secure);
        }
        if secure != self.chip_input.is_secure() {
            self.chip_input.set_secure(secure);
        }
        frame.headers.clear();
        let mut hits = Vec::new();
        let mut layout = Layout::List;
        match screen {
            Screen::List { sections } | Screen::Grid { sections, .. } => {
                let multiline = frame.view.multiline_query();
                let mut grid = if let Screen::Grid { columns, .. } = screen {
                    Some(Grid {
                        columns: usize::from(columns.max(1)),
                        rows: vec![],
                    })
                } else {
                    None
                };
                for section in sections {
                    if !section.items.is_empty()
                        && let Some(title) = &section.title
                    {
                        frame.headers.insert(hits.len(), title.clone());
                    }
                    if let Some(grid) = &mut grid {
                        let start = hits.len();
                        let end = start + section.items.len();
                        grid.rows.extend(
                            (start..end)
                                .step_by(grid.columns)
                                .map(|i| i..end.min(i + grid.columns)),
                        );
                    }
                    hits.extend(section.items.iter().cloned().map(|mut item| {
                        if multiline
                            && !item
                                .actions
                                .iter()
                                .any(|a| matches!(a.run, Run::Effect(Effect::EditInput)))
                        {
                            item = item.action(
                                Action::new("Edit Input", Effect::EditInput)
                                    .shortcut(Shortcut("cmd+e")),
                            );
                        }
                        Hit {
                            item: ItemRef {
                                plugin: frame.host.plugin(),
                                key: item.key.clone(),
                            },
                            data: streamer::project(self.streamer, item).into(),
                            stratum: Stratum::Normal,
                            score: 0,
                        }
                    }));
                }
                if let Some(grid) = grid {
                    layout = Layout::Grid(grid);
                }
            }
            Screen::Detail(detail) => layout = Layout::Detail(detail.into()),
            Screen::Form(form) => {
                let old = mem::take(&mut frame.layout);
                layout = Layout::Form(crate::form::Fields::sync(form, old, self.streamer));
            }
        }
        frame.layout = layout;
        if matches!(frame.layout, Layout::Form(_) | Layout::Detail(_))
            && self.query_mode != QueryMode::Bar
        {
            self.set_query_mode(QueryMode::Bar);
        }
        self.list.replace(hits);
        self.refresh_preview();
    }

    /// Recompute on a new screen snapshot or selection, never during rendering.
    pub fn refresh_preview(&mut self) {
        if let Some(item) = &self.preview_hold
            && !self
                .list
                .selected()
                .is_some_and(|h| h.item == *item && h.data.sensitive.is_some())
        {
            self.cancel_preview_reveal();
        }
        let Some(frame) = self.stack.last_mut() else {
            // Root keyboard and pointer selection changes share this path.
            self.calendar_interacted = true;
            return;
        };
        if !frame.host.is_active() {
            return;
        }
        frame.preview = None;
        if !matches!(frame.layout, Layout::List | Layout::Grid(_)) {
            return;
        }
        frame
            .view
            .selected(self.list.selected().map(|h| &h.item.key));
        let Some(hit) = self.list.selected() else {
            return;
        };
        let Some(detail) = frame.view.detail(&hit.item.key) else {
            self.cancel_preview_reveal();
            return;
        };
        let mut preview = CachedDetail::from(detail);
        if self.streamer && hit.data.sensitive.is_some() && self.preview_hold.is_none() {
            preview.mask();
        } else {
            preview.language = frame.view.detail_language(&hit.item.key);
        }
        frame.preview = Some(preview);
    }
}

/// Presentation state for the latest plugin screen.
#[derive(Default)]
pub(crate) enum Layout {
    #[default]
    List,
    Grid(Grid),
    Detail(CachedDetail),
    Form(crate::form::Fields),
}

/// Sections start fresh rows; each range indexes the shared flattened hit list.
pub(crate) struct Grid {
    pub columns: usize,
    pub rows: Vec<std::ops::Range<usize>>,
}
impl Grid {
    /// Find the virtual row containing a flattened selection.
    pub fn row(&self, index: usize) -> usize {
        self.rows.partition_point(|r| r.end <= index)
    }
    /// Wrap both axes, clamping the column when the destination row is short.
    pub fn step(&self, index: usize, key: &rune::Key) -> usize {
        use rune::Key;
        let y = self.row(index);
        let Some(row) = self.rows.get(y) else {
            return index;
        };
        let x = index - row.start;
        let n = self.rows.len();
        let next = match key {
            Key::Left => return row.start + (x + row.len() - 1) % row.len(),
            Key::Right => return row.start + (x + 1) % row.len(),
            Key::Up => &self.rows[(y + n - 1) % n],
            Key::Down => &self.rows[(y + 1) % n],
            _ => return index,
        };
        (next.start + x).min(next.end - 1)
    }
}
impl Shell {
    /// Root results use the list layout without a frame.
    pub fn layout(&self) -> &Layout {
        self.stack.last().map_or(&Layout::List, |f| &f.layout)
    }
    pub(super) fn refresh_active_view(&mut self, tx: &mut Tx) {
        let was_editor = self.query_mode == QueryMode::Editor;
        self.refresh_view();
        if was_editor && self.query_mode != QueryMode::Editor {
            self.focus_active(tx);
        }
    }

    pub(super) fn focus_active(&mut self, tx: &mut Tx) {
        if let Layout::Form(fields) = self.layout()
            && !fields.edits.is_empty()
        {
            self.focus_field(fields.active, tx);
        } else if matches!(self.query_mode, QueryMode::Editor) {
            tx.focus_when_shown("query-editor", false);
        } else {
            tx.focus_when_shown("query", false);
        }
    }
}

/// Rune can reference shared text directly, including long script output.
pub(crate) struct CachedDetail {
    pub hidden: bool,
    pub markdown: Rc<str>,
    pub language: Option<&'static str>,
    pub metadata: Vec<(Rc<str>, Rc<str>, bool)>,
    pub image: Option<ImageSrc>,
}
impl CachedDetail {
    pub(super) fn mask(&mut self) {
        self.hidden = true;
        self.markdown = "Hidden in streamer mode".into();
        self.language = None;
        self.image = None;
        for (_, value, sensitive) in &mut self.metadata {
            if *sensitive {
                *value = "••••••".into();
            }
        }
    }
}
impl From<Detail> for CachedDetail {
    fn from(detail: Detail) -> Self {
        Self {
            markdown: detail.markdown.into(),
            hidden: false,
            language: None,
            metadata: detail
                .metadata
                .into_iter()
                .map(|row| (row.key.into(), row.value.into(), row.sensitive))
                .collect(),
            image: detail.image,
        }
    }
}
