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
    /// Editable snapshot of the fields owned by the current view.
    Form(Form),
}

/// A form in focus order with a label for its submit action.
#[derive(Clone, Debug)]
pub struct Form {
    pub fields: Vec<Field>,
    pub submit_title: String,
}

/// A field's current presentation. The view owns its value and validation error.
#[derive(Clone, Debug)]
pub struct Field {
    /// Stable identifier passed back to [`View::set_field`].
    pub id: &'static str,
    pub label: String,
    pub value: String,
    pub placeholder: String,
    pub error: Option<String>,
    pub kind: FieldKind,
}

/// Input control used to edit a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// Plain text input.
    Text,
    /// Secure input whose characters are masked on screen.
    Password,
    /// Multiline form text, masked in Streamer Mode.
    Multiline,
    /// Ordered pairs of stored value and visible label.
    Dropdown(Vec<(String, String)>),
}

impl Field {
    /// Create an empty text field without a validation error.
    pub fn text(id: &'static str, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            value: String::new(),
            placeholder: String::new(),
            error: None,
            kind: FieldKind::Text,
        }
    }

    /// Create an empty secure input.
    pub fn password(id: &'static str, label: impl Into<String>) -> Self {
        Self {
            kind: FieldKind::Password,
            ..Self::text(id, label)
        }
    }

    /// Create an empty multiline text field.
    pub fn multiline(id: &'static str, label: impl Into<String>) -> Self {
        Self {
            kind: FieldKind::Multiline,
            ..Self::text(id, label)
        }
    }

    /// Create a picker from (value, label) pairs. Set the selection with [`Self::value`].
    pub fn dropdown(
        id: &'static str,
        label: impl Into<String>,
        options: Vec<(String, String)>,
    ) -> Self {
        Self {
            kind: FieldKind::Dropdown(options),
            ..Self::text(id, label)
        }
    }

    /// Set the current text or selected option value.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    /// Set the hint shown while the input is empty.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Display a validation message beneath this field.
    pub fn error(mut self, error: impl Into<String>) -> Self {
        self.error = Some(error.into());
        self
    }
}

/// One labelled metadata row in a detail pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub key: String,
    pub value: String,
    pub sensitive: bool,
}

impl Metadata {
    /// Create a public metadata row.
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
            sensitive: false,
        }
    }

    /// Mark this row sensitive while its item preview is masked; the shell then shows bullets instead of the value.
    pub fn sensitive(mut self) -> Self {
        self.sensitive = true;
        self
    }
}

/// Rich content for a detail pane.
#[derive(Clone, Debug)]
pub struct Detail {
    pub markdown: String,
    pub image: Option<ImageSrc>,
    pub metadata: Vec<Metadata>,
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
    pub keywords: Vec<&'static str>,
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

impl Outcome {
    /// Extract the view for callers that require an open command to succeed.
    ///
    /// # Panics
    /// Panics on effects, including a retry HUD. Interactive callers should match both variants.
    #[track_caller]
    pub fn unwrap(self) -> Box<dyn View> {
        match self {
            Self::Push(view) => view,
            Self::Done(_) => panic!("expected a view"),
        }
    }
}

/// Thread-safe plugin entry points.
pub trait Plugin: Send + Sync + 'static {
    /// Return stable registrations synchronously during registry construction.
    fn manifest(&self) -> Manifest;
    /// Initialize at startup or on a replacement worker. Retain the host for background publication.
    fn start(&self, _host: Host) {}
    /// Stop timers and workers on replacement or shutdown. Called before the
    /// registry releases this instance; outstanding work may still hold a host.
    fn stop(&self) {}
    /// Return owned matches on a search worker. Concurrent searches may overlap. Keys starting with `command/` are reserved.
    fn suggest(&self, _q: &Query) -> Vec<Item> {
        Vec::new()
    }
    /// Create a UI-thread view for a command, transferring ownership to the shell.
    fn open(&self, _cmd: &CommandId, _host: Host) -> Option<Box<dyn View>> {
        None
    }
    /// Create a view with the query captured at explicit activation; generic/hotkey opens pass an empty query. Defaults to [`Self::open`].
    fn open_with_query(
        &self,
        cmd: &CommandId,
        host: Host,
        _query: &Query,
    ) -> Option<Box<dyn View>> {
        self.open(cmd, host)
    }
    /// Handle an owned action payload on the UI thread. Spawn blocking work through the host.
    fn perform(&self, _p: Payload, _host: &Host) -> Outcome {
        Outcome::Done(Vec::new())
    }
    /// Handle inline values collected by the shell. Defaults to [`Self::perform`].
    fn perform_with_args(&self, p: Payload, _args: Vec<String>, host: &Host) -> Outcome {
        self.perform(p, host)
    }
    /// Handle a notification on the UI thread or during replay on the replacement worker.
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
    /// Return the editable query when the shell pushes this view on the UI thread.
    /// The shell places the cursor at the end of the text.
    fn initial_query(&self) -> String {
        String::new()
    }
    /// Accept line breaks in the query on the UI thread. Enter still runs the
    /// selected action, and Shift+Enter inserts a newline.
    fn multiline_query(&self) -> bool {
        false
    }
    /// Take a replacement query on the UI thread. The shell asks only while this
    /// view is on top: after it is pushed and after each [`Self::poll`]. It shows
    /// the text selected, so typing replaces it, then calls [`Self::set_query`]
    /// with it as if the user had typed it. Drop a queued replacement once the
    /// user types.
    fn take_query(&mut self) -> Option<String> {
        None
    }
    /// Apply input on the UI thread; schedule expensive filtering on a worker.
    fn set_query(&mut self, _q: &str) {}
    /// Apply an edit on the UI thread. The view owns the field values and errors.
    fn set_field(&mut self, _id: &str, _value: String) {}
    /// Submit on the UI thread. Keep validation errors in the view for the next screen.
    fn submit(&mut self, _host: &Host) -> Outcome {
        Outcome::Done(Vec::new())
    }
    /// Collect completed jobs on the UI thread and report whether to redraw.
    fn poll(&mut self) -> bool {
        false
    }
    /// Describe the current UI, borrowing sections until the next mutation.
    fn screen(&self) -> Screen<'_>;
    /// Handle list or grid selection changes on the UI thread, including after
    /// results refresh. `None` means no item is selected. Schedule preview or
    /// pagination work here so [`Self::detail`] remains a pure getter.
    fn selected(&mut self, _key: Option<&ItemKey>) {}
    /// Borrow the original file for a thumbnail without building preview text or metadata.
    fn original_image(&self, _key: &ItemKey) -> Option<&std::path::Path> {
        None
    }
    /// Return owned detail content for the selected key on the UI thread.
    fn detail(&self, _key: &ItemKey) -> Option<Detail> {
        None
    }
    /// Return the language for rendering the selected item's detail text as code.
    /// `None` keeps the default text rendering.
    fn detail_language(&self, _key: &ItemKey) -> Option<&'static str> {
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
    /// Schedule a job from any thread to run once off the UI thread after `delay`.
    /// The default sleeps in a spawned job. Shells can override it with a shared timer.
    fn spawn_after(&self, delay: std::time::Duration, job: Box<dyn FnOnce() + Send>) {
        self.spawn(Box::new(move || {
            std::thread::sleep(delay);
            job();
        }));
    }
    /// Request a UI poll from any thread without blocking the caller.
    fn wake(&self);
    /// Accept effects from any thread. The shell executes them on the UI thread
    /// with the normal dismissal policy. The default implementation ignores them.
    fn emit(&self, _plugin: PluginId, _effects: Vec<Effect>) {}
    /// Reply with clipboard text or `None` if no text is available.
    /// The reply may run on any thread; never assume it runs on the UI thread.
    fn read_clipboard_text(&self, reply: Box<dyn FnOnce(Option<String>) + Send>) {
        reply(None);
    }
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
            keywords: Vec::new(),
            title,
            icon: Icon::None,
            default_hotkey: None,
        }
    }
    /// Add a keyword for root search.
    pub fn keyword(mut self, k: &'static str) -> Self {
        self.keywords.push(k);
        self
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
