use crate::*;
use std::path::PathBuf;
/// Named group of view items.
#[derive(Clone, Debug)]
pub struct Section {
    pub title: Option<String>,
    pub items: Vec<Item>,
}
/// Current presentation of a view.
#[derive(Clone, Debug)]
pub enum Screen<'a> {
    List {
        sections: &'a [Section],
    },
    Grid {
        columns: u8,
        sections: &'a [Section],
    },
    Detail(Detail),
}
/// Rich content for a detail pane.
#[derive(Clone, Debug)]
pub struct Detail {
    pub markdown: String,
    pub image: Option<ImageSrc>,
    pub metadata: Vec<(String, String)>,
}

/// Plugin identity and registrations.
#[derive(Clone, Debug)]
pub struct Manifest {
    pub id: PluginId,
    pub name: &'static str,
    pub commands: Vec<Command>,
    pub subscriptions: Vec<Topic>,
}

/// Entry point into a plugin view.
#[derive(Clone, Debug)]
pub struct Command {
    pub id: CommandId,
    pub title: &'static str,
    pub icon: Icon,
    pub default_hotkey: Option<&'static str>,
}

/// Event subscription category.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Topic {
    Clipboard,
    PanelShown,
}
/// Notification delivered to subscribed plugins.
#[derive(Clone, Debug)]
pub enum Event {
    ClipboardChanged(Clip),
    PanelShown,
}
/// Effects to execute or a view to present.
pub enum Outcome {
    /// Execute these effects. An empty vector means do nothing; dismissal requires an effect.
    Done(Vec<Effect>),
    Push(Box<dyn View>),
}

/// Thread-safe plugin entry points.
pub trait Plugin: Send + Sync + 'static {
    /// Return stable registrations synchronously during registry construction.
    fn manifest(&self) -> Manifest;
    /// Initialize on the UI thread; retain the host for background publication.
    fn start(&self, _host: Host) {}
    /// Return owned matches on a search worker. Concurrent searches may overlap. Keys starting with `command/` are reserved.
    fn suggest(&self, _q: &Query) -> Vec<Item> {
        Vec::new()
    }
    /// Create a UI-thread view for a command, transferring ownership to the shell.
    fn open(&self, _cmd: &CommandId, _host: Host) -> Option<Box<dyn View>> {
        None
    }
    /// Handle an owned action payload on the UI thread. Spawn blocking work through the host.
    fn perform(&self, _p: Payload, _host: &Host) -> Outcome {
        Outcome::Done(Vec::new())
    }
    /// Handle a borrowed notification on the UI thread; spawn any blocking work.
    fn on_event(&self, _ev: &Event, _host: &Host) {}
}
/// UI-thread state for an open command.
pub trait View {
    /// Borrow the navigation title on the UI thread.
    fn title(&self) -> &str;
    /// Borrow the search prompt on the UI thread.
    fn placeholder(&self) -> &str {
        "Search"
    }
    /// Apply input on the UI thread; schedule expensive filtering on a worker.
    fn set_query(&mut self, q: &str);
    /// Collect completed jobs on the UI thread and report whether to redraw.
    fn poll(&mut self) -> bool {
        false
    }
    /// Describe the current UI, borrowing sections until the next mutation.
    fn screen(&self) -> Screen<'_>;
    /// Return owned detail content for the selected key on the UI thread.
    fn detail(&self, _key: &ItemKey) -> Option<Detail> {
        None
    }
    /// Handle a view action on the UI thread and return effects or a new view.
    fn perform(&mut self, _p: Payload, _host: &Host) -> Outcome {
        Outcome::Done(Vec::new())
    }
}

/// Shell facilities shared by plugins.
pub trait Services: Send + Sync + 'static {
    /// Accept a job from any thread and run it once off the UI thread.
    fn spawn(&self, job: Box<dyn FnOnce() + Send>);
    /// Request a UI poll from any thread without blocking the caller.
    fn wake(&self);
    /// Return the shared application data root from any thread.
    fn data_dir(&self) -> PathBuf;
    /// Return the shared application cache root from any thread.
    fn cache_dir(&self) -> PathBuf;
}
impl Manifest {
    pub fn new(id: &'static str, name: &'static str) -> Self {
        Self {
            id: PluginId(id),
            name,
            commands: vec![],
            subscriptions: vec![],
        }
    }
    pub fn command(mut self, c: Command) -> Self {
        self.commands.push(c);
        self
    }
    pub fn subscribe(mut self, t: Topic) -> Self {
        self.subscriptions.push(t);
        self
    }
}
impl Command {
    pub fn view(id: &'static str, title: &'static str) -> Self {
        Self {
            id: CommandId(id),
            title,
            icon: Icon::None,
            default_hotkey: None,
        }
    }
    pub fn hotkey(mut self, h: &'static str) -> Self {
        self.default_hotkey = Some(h);
        self
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = i;
        self
    }
}
