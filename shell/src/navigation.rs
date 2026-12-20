//! Each pushed view saves its parent's editor and selection. The active editor and
//! selection stay on Shell so all screens share the same key and action handlers.
use crate::{Shell, state::Selection, streamer};
use rune::{TextEdit, Tx};
use sigil_core::*;
use std::{
    collections::{HashMap, HashSet},
    mem,
    rc::Rc,
};

/// A live view and the parent state restored when it is popped.
pub(crate) struct Frame {
    pub(super) id: u64,
    command: Option<CommandRef>,
    generation: Option<u64>,
    pub host: Host,
    pub view: Box<dyn View>,
    parent_input: TextEdit,
    parent_list: Selection,
    pub headers: HashMap<usize, String>,
    pub layout: Layout,
    pub preview: Option<CachedDetail>,
    pub revealed: HashSet<ItemKey>,
}

impl Shell {
    /// Open a plugin command in the current panel.
    pub fn open_command(&mut self, cmd: CommandRef, tx: &mut Tx) -> bool {
        if cmd == crate::settings::COMMAND {
            self.open_settings(tx);
            return true;
        }
        let opened = self.registry.open(&cmd);
        self.finish_command(cmd, opened, tx)
    }

    pub(super) fn finish_command(&mut self, cmd: CommandRef, opened: Opened, tx: &mut Tx) -> bool {
        let Opened {
            outcome,
            generation,
        } = opened;
        match outcome {
            Outcome::Push(view) => self.push_frame(cmd.plugin, Some(cmd), generation, view, tx),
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
        self.push_frame(plugin, None, generation, view, tx);
    }
    pub(super) fn push_frame(
        &mut self,
        plugin: PluginId,
        command: Option<CommandRef>,
        generation: Option<u64>,
        view: Box<dyn View>,
        tx: &mut Tx,
    ) {
        // Returning to this parent later must not revive a pending Pop.
        self.action_frame = None;
        self.next_frame_id += 1;
        self.cancel_search();
        self.inline_args = None;
        self.hud = None;
        self.list.action = None;
        let mut view = view;
        let query = view.initial_query();
        if !query.is_empty() {
            view.set_query(&query);
        }
        let mut input = TextEdit::new(query);
        input.focused = true;
        input.set_single_line(!view.multiline_query());
        self.stack.push(Frame {
            id: self.next_frame_id,
            command,
            generation,
            host: self.registry.host(plugin),
            view,
            parent_input: mem::replace(&mut self.input, input),
            parent_list: mem::take(&mut self.list),
            headers: HashMap::new(),
            layout: Layout::List,
            preview: None,
            revealed: command
                .and_then(|cmd| self.revealed_commands.remove(&cmd))
                .unwrap_or_default(),
        });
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
        let Some(frame) = self.stack.pop() else {
            return false;
        };
        if frame.host.is_active()
            && let Some(command) = frame.command
            && !frame.revealed.is_empty()
        {
            self.revealed_commands.insert(command, frame.revealed);
        }
        self.input = frame.parent_input;
        self.input.focused = true;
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
        let mut input = TextEdit::new(text);
        input.focused = true;
        input.set_single_line(!frame.view.multiline_query());
        input.set_secure(self.input.is_secure());
        input.set_selection(0, input.text.len());
        self.input = input;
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
        let secure =
            self.streamer && (sensitive || (self.input.is_secure() && !self.input.text.is_empty()));
        if secure != self.input.is_secure() {
            self.input.set_secure(secure);
        }
        frame.headers.clear();
        let mut hits = Vec::new();
        let mut layout = Layout::List;
        match screen {
            Screen::List { sections } | Screen::Grid { sections, .. } => {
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
                    hits.extend(section.items.iter().map(|item| {
                        Hit {
                            item: ItemRef {
                                plugin: frame.host.plugin(),
                                key: item.key.clone(),
                            },
                            data: streamer::project(
                                self.streamer,
                                item.clone(),
                                frame.revealed.contains(&item.key),
                            )
                            .into(),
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
                layout = Layout::Form(crate::form::Fields::sync(form, old));
            }
        }
        frame.layout = layout;
        self.list.replace(hits);
        self.refresh_preview();
    }

    /// Recompute on a new screen snapshot or selection, never during rendering.
    pub fn refresh_preview(&mut self) {
        let Some(frame) = self.stack.last_mut() else {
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
        let Some(mut detail) = frame.view.detail(&hit.item.key) else {
            return;
        };
        let language = if streamer::masked(
            self.streamer,
            &hit.data,
            frame.revealed.contains(&hit.item.key),
        ) {
            detail.markdown = "Hidden in streamer mode".into();
            detail.image = None;
            None
        } else {
            frame.view.detail_language(&hit.item.key)
        };
        frame.preview = Some(CachedDetail {
            language,
            ..detail.into()
        });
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
    fn focus_active(&mut self, tx: &mut Tx) {
        if let Layout::Form(fields) = self.layout()
            && !fields.edits.is_empty()
        {
            self.focus_field(fields.active, tx);
        } else {
            tx.focus_when_shown("query", false);
        }
    }
}

/// Rune can reference shared text directly, including long script output.
pub(crate) struct CachedDetail {
    pub markdown: Rc<str>,
    pub language: Option<&'static str>,
    pub metadata: Vec<(Rc<str>, Rc<str>)>,
    pub image: Option<ImageSrc>,
}
impl From<Detail> for CachedDetail {
    fn from(detail: Detail) -> Self {
        Self {
            markdown: detail.markdown.into(),
            language: None,
            metadata: detail
                .metadata
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            image: detail.image,
        }
    }
}
