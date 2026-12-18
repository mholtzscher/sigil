//! Each pushed view saves its parent's editor and selection. The active editor and
//! selection stay on Shell so all screens share the same key and action handlers.
use crate::{Shell, state::Selection, streamer};
use launcher_core::*;
use rune::{TextEdit, Tx};
use std::{
    collections::{HashMap, HashSet},
    mem,
};

/// A live view and the parent state restored when it is popped.
pub(crate) struct Frame {
    command: Option<CommandRef>,
    pub host: Host,
    pub view: Box<dyn View>,
    parent_input: TextEdit,
    parent_list: Selection,
    pub headers: HashMap<usize, String>,
    pub unsupported: bool,
    pub revealed: HashSet<ItemKey>,
}

impl Shell {
    /// Open a plugin command in the current panel.
    pub fn open_command(&mut self, cmd: CommandRef, tx: &mut Tx) -> bool {
        let Some(view) = self.registry.open(&cmd) else {
            return false;
        };
        self.push_frame(cmd.plugin, Some(cmd), view, tx);
        true
    }

    /// Suspend the parent without allowing a late root search to replace this view.
    pub fn push(&mut self, plugin: PluginId, view: Box<dyn View>, tx: &mut Tx) {
        self.push_frame(plugin, None, view, tx);
    }
    fn push_frame(
        &mut self,
        plugin: PluginId,
        command: Option<CommandRef>,
        view: Box<dyn View>,
        tx: &mut Tx,
    ) {
        self.cancel_search();
        self.hud = None;
        self.list.action = None;
        let mut input = TextEdit::new("");
        input.focused = true;
        self.stack.push(Frame {
            command,
            host: self.registry.host(plugin),
            view,
            parent_input: mem::replace(&mut self.input, input),
            parent_list: mem::take(&mut self.list),
            headers: HashMap::new(),
            unsupported: false,
            revealed: command
                .and_then(|cmd| self.revealed_commands.remove(&cmd))
                .unwrap_or_default(),
        });
        self.refresh_view();
        tx.focus("query", false);
        tx.scroll_to_y("viewport", 0.);
    }

    /// Restore the entire parent editor, including its caret and query.
    pub fn pop(&mut self, tx: &mut Tx) -> bool {
        let Some(frame) = self.stack.pop() else {
            return false;
        };
        if let Some(command) = frame.command
            && !frame.revealed.is_empty()
        {
            self.revealed_commands.insert(command, frame.revealed);
        }
        self.input = frame.parent_input;
        self.input.focused = true;
        self.list = frame.parent_list;
        self.hud = None;
        if self.stack.is_empty() {
            self.project_root();
            self.request();
        } else {
            self.refresh_view();
        }
        self.scroll(tx);
        tx.focus("query", false);
        true
    }

    /// Reuse the root list model, scoping each key to the active view's plugin.
    pub fn refresh_view(&mut self) {
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        let screen = frame.view.screen();
        // A filter can remove every private row. Keep its query protected until cleared.
        let sensitive = match &screen {
            Screen::List { sections } | Screen::Grid { sections, .. } => sections
                .iter()
                .flat_map(|section| &section.items)
                .any(|item| item.sensitive.is_some()),
            Screen::Detail(_) => false,
        };
        let secure =
            self.streamer && (sensitive || (self.input.is_secure() && !self.input.text.is_empty()));
        if secure != self.input.is_secure() {
            self.input.set_secure(secure);
        }
        frame.headers.clear();
        let mut hits = Vec::new();
        frame.unsupported = match screen {
            Screen::List { sections } => {
                for section in sections {
                    if !section.items.is_empty()
                        && let Some(title) = &section.title
                    {
                        frame.headers.insert(hits.len(), title.clone());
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
                false
            }
            Screen::Grid { .. } | Screen::Detail(_) => true,
        };
        self.list.replace(hits);
    }
}
