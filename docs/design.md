# Sigil — approved design contract (slice 1)

Approved by the user on 2026-12-18. This file is the contract for writers. Deviations need the root's approval.

## Product
Name: Sigil (renamed from "launcher" 2026-12-18; clean break, no data migration).

A keyboard-driven launcher on Rune (Rust GPU UI, https://github.com/anomalyco/rune, pinned rev
e3d4646fecabbf0f40554cc13dc5ba7749964a4d; local read-only clone at /tmp/opencode/rune-eval/rune).
macOS primary, Linux secondary. Plugins: Apps, AWS Environments, Calendar (macOS only), Clipboard History,
Dev Tools, Emoji, GIF search, GitHub, Processes, Quicklinks, and Scripts. Slice 1 builds: core + shell + apps plugin.

## Architecture
- One Rust `Plugin` trait. Plugins return DATA (Items, Actions, Effects, Screens), never Rune elements.
- `core` crate: domain types, Plugin/View traits, Host, Registry (owns catalogs), search/ranking, frecency, Latest.
  core has NO Rune dependency.
- `shell` crate: the only crate depending on Rune. Panel, root search UI, effect execution, hotkey, config.
- `plugins/<name>` crates depend on core only (+ their own small deps). Dev Tools and Clipboard
  History also depend on `sigil-message`.
- `message` (`sigil-message`): internal shared library for encrypted-text operations. It is not
  a plugin: it registers no commands, publishes no items, and owns no catalog slot.
- Each plugin writes only its own catalog slot (via its Host). Catalogs merged at search time.
- Core `Frecency` owns usage history. The shell writes it at root activation (gates below).

## Workspace layout
```
~/code/sigil/
  Cargo.toml                 [workspace] members = ["core", "model", "shell", "plugins/*"], resolver = "3", edition 2024
  rust-toolchain.toml        channel = "1.99.1", components = ["clippy", "rustfmt"]  (matches Rune's pin)
  .gitignore                 /target
  core/                      package name "sigil-core", lib name sigil_core
  model/                     package name "sigil-model", workspace-only binary serving tear model tests (TEAR_DET=1 tear test model/Cargo.toml)
  message/                   package name "sigil-message" (internal shared library, not a plugin)
  shell/                     package name "sigil" (binary), the Rune app
  plugins/apps/              package name "sigil-apps"
```

## core public API (shape; writers may add private helpers, not public surface, without approval)

```rust
// ids
pub struct PluginId(pub &'static str);           // Copy, Eq, Hash, Debug, Display
pub struct ItemKey(Arc<str>);                    // Clone, Eq, Hash, Debug; From<&str>, From<String>; as_str()
pub struct ItemRef { pub plugin: PluginId, pub key: ItemKey }  // Clone, Eq, Hash, Debug; serde as "plugin/key" string
pub struct CommandId(pub &'static str);
pub struct CommandRef { pub plugin: PluginId, pub command: CommandId }
pub struct Payload(pub Arc<str>);                // plugin-defined opaque string

// items
pub struct Argument { pub placeholder: String, pub optional: bool, pub kind: FieldKind }
pub struct Item {
    pub key: ItemKey, pub title: String, pub subtitle: Option<String>,
    pub keywords: Vec<String>, pub icon: Icon, pub accessories: Vec<Accessory>,
    pub attention: Option<Attention>,
    pub arguments: Vec<Argument>, pub actions: Actions,
}
// builder: Item::new(key, title, primary: Action) -> Item (attention defaults to None); .subtitle(..) .keyword(..) .icon(..) .accessory(..) .attention(..) .arguments(..) .action(more)
pub struct Actions { primary: Action, rest: Vec<Action> }   // non-empty by construction; primary(), iter(), len()
pub struct Action { pub title: Cow<'static, str>, pub shortcut: Option<Shortcut>, pub run: Run }
// Action::new(title, impl Into<Run>) ; .shortcut(Shortcut)
pub struct Shortcut(pub &'static str);           // accelerator string like "cmd+enter", "cmd+shift+c"
pub enum Run { Effect(Effect), Plugin(Payload) } // From<Effect>, From<Payload>
pub enum Effect {                                // Clone + Send + Sync + Debug
    Open(PathBuf), OpenUrl(String), Reveal(PathBuf),
    Copy(Clip), Paste(Clip),                     // Paste: hide panel, write clipboard, Cmd+V to previous app (shell; slice 1 falls back to Copy + HUD)
    OpenCommand(CommandRef), Hud(String),
    Close,                                       // hide the panel; nothing else. (Approved review change: an empty Outcome::Done means "do nothing", NOT hide.)
}
pub enum Icon { None, App(PathBuf), File(PathBuf), Themed(String), Emoji(Arc<str>), Image(ImageSrc), Favicon(String), Symbol(&'static str) }
pub enum ImageSrc { Url(String), File(PathBuf) }
pub enum Accessory { Text(String), Tag(String) }
pub enum Attention { Important, TimeSensitive, Critical }  // None on Item = no attention. Critical is currently used only in fixtures.
pub struct Clip { pub text: Option<String>, pub html: Option<String>, pub image_png: Option<Arc<[u8]>>,
                  pub files: Vec<PathBuf>, pub url: Option<String>, pub custom: Vec<(String, Arc<[u8]>)>,
                  pub source_app: Option<String>, pub concealed: bool }   // Clip::text(s), Clip::default()

// screens (for View plugins; slice 1 defines them, shell may render only List)
pub struct Section { pub title: Option<String>, pub items: Vec<Item> }
pub enum Screen<'a> { List { sections: &'a [Section] }, Grid { columns: u8, sections: &'a [Section] }, Detail(Detail) }
pub struct Metadata { pub key: String, pub value: String, pub sensitive: bool }  // Metadata::new(key, value); .sensitive() marks the value for masking while its item preview is masked
pub struct Detail { pub markdown: String, pub image: Option<ImageSrc>, pub metadata: Vec<Metadata> }

// plugin contract
pub struct Manifest { pub id: PluginId, pub name: &'static str, pub commands: Vec<Command>, pub subscriptions: Vec<Topic> }
// Manifest::new(id: &'static str, name) ; .command(Command) ; .subscribe(Topic)
pub struct Command { pub id: CommandId, pub title: &'static str, pub keywords: Vec<&'static str>, pub icon: Icon, pub default_hotkey: Option<&'static str> }
// Command::view(id, title) ; .keyword(..) ; .hotkey(..) ; .icon(..)
pub enum Topic { Clipboard, PanelShown }
pub enum Event { ClipboardChanged(Clip), PanelShown }
pub enum Outcome { Done(Vec<Effect>), Push(Box<dyn View>) }

pub trait Plugin: Send + Sync + 'static {
    fn manifest(&self) -> Manifest;
    fn start(&self, host: Host) {}
    fn suggest(&self, q: &Query) -> Vec<Item> { Vec::new() }   // runs OFF the UI thread inside the search job
    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> { None }
    // open_with_query(cmd, host, query) defaults to open(cmd, host); only explicit root command
    // activation supplies the search query.
    fn perform(&self, p: Payload, host: &Host) -> Outcome { Outcome::Done(Vec::new()) }
    fn perform_with_args(&self, p: Payload, _args: Vec<String>, host: &Host) -> Outcome { self.perform(p, host) }
    fn on_event(&self, ev: &Event, host: &Host) {}
}
pub trait View {                                     // UI thread only
    fn title(&self) -> &str;
    fn placeholder(&self) -> &str { "Search" }
    fn set_query(&mut self, q: &str);
    fn poll(&mut self) -> bool { false }
    fn screen(&self) -> Screen<'_>;
    fn detail(&self, key: &ItemKey) -> Option<Detail> { None }
    fn detail_language(&self, key: &ItemKey) -> Option<&'static str> { None }
    fn perform(&mut self, p: Payload, host: &Host) -> Outcome { Outcome::Done(Vec::new()) }
}

// host
pub trait Services: Send + Sync + 'static {         // implemented by the shell (and by test fakes)
    fn spawn(&self, job: Box<dyn FnOnce() + Send>);
    fn wake(&self);                                  // ask the UI to poll soon
    fn data_dir(&self) -> PathBuf;                   // app data root; Host appends plugin id
    fn cache_dir(&self) -> PathBuf;
}
#[derive(Clone)] pub struct Host { /* plugin: PluginId, catalogs: Catalogs, services: Arc<dyn Services> */ }
impl Host {
    pub fn plugin(&self) -> PluginId;
    pub fn publish(&self, items: Vec<Item>);         // replaces ONLY this plugin's catalog; wakes the UI
    pub fn spawn(&self, f: impl FnOnce() + Send + 'static);
    pub fn wake(&self);
    pub fn latest<T: Send + 'static>(&self) -> Latest<T>;
    pub fn data_dir(&self) -> PathBuf;               // <data root>/<plugin id>, created on demand
    pub fn cache_dir(&self) -> PathBuf;
}
// Latest<T>: newest-request-wins background job. request(f: FnOnce()->T + Send) bumps a generation, runs f via
// services.spawn, stores the result only if no newer request happened, then wakes. take() -> Option<T> on UI thread.
// cancel(). Dropping cancels (results discarded).

// catalogs + registry
#[derive(Clone)] pub struct Catalogs { /* Arc<RwLock<HashMap<PluginId, Arc<[Arc<Item>]>>>> + AtomicU64 version */ }
// publish(plugin, Vec<Item>), snapshot() -> CatalogSnapshot (cheap Arc clone of the map), version() -> u64
pub struct Registry { /* plugins: Vec<Arc<dyn Plugin>> keyed by id, catalogs: Catalogs, services */ }
impl Registry {
    pub fn new(plugins: Vec<Arc<dyn Plugin>>, services: Arc<dyn Services>) -> Result<Self, RegistryError>; // duplicate ids -> Err
    pub fn start(&self);                              // plugin.start(host) for each; also publishes each plugin's commands as root items (title, icon, keywords; Effect::OpenCommand)
    pub fn host(&self, plugin: PluginId) -> Host;
    pub fn manifests(&self) -> Vec<Manifest>;
    pub fn catalog_version(&self) -> u64;             // delegates to Catalogs::version(); shell reruns search when it changes
    pub fn search_job(&self, q: Query, frecency: FrecencySnapshot, limit: usize) -> impl FnOnce() -> Vec<Hit> + Send + 'static;
    pub fn perform(&self, item: &ItemRef, p: Payload) -> Outcome;
    pub fn perform_with_args(&self, item: &ItemRef, p: Payload, args: Vec<String>) -> Outcome;
    pub fn open(&self, cmd: &CommandRef) -> Option<Box<dyn View>>;
    pub fn dispatch(&self, ev: &Event);               // to plugins subscribed to the event's Topic
}
// Commands published as root items live in a catalog slot owned by the registry for that plugin, not mixed into
// the plugin's own publish() slot (so a plugin's publish never erases its commands).

// search
pub struct Query { /* raw, trimmed */ }  // Query::new(&str); as_str(); is_empty(); split_keyword() -> Option<(&str, &str)> (first word, rest; rest non-empty)
pub enum Stratum { Typo, Normal, Latched, Suggested }  // ordered lowest to highest; non-compensable ranking tier
pub struct Hit { pub item: ItemRef, pub data: Arc<Item>, pub stratum: Stratum, pub score: i64 }
pub fn search(snapshot: &CatalogSnapshot, suggestions: Vec<(PluginId, Vec<Item>)>, q: &Query, frecency: &FrecencySnapshot, limit: usize) -> Vec<Hit>;
// - Candidates: suggestions, then catalog, deduped by ItemRef (suggestion wins).
// - Sensitive items (data.sensitive.is_some()) rank at usage = affinity = 0.0. They never latch, boost, or lead an empty query.
// - Empty query: every unique item (suggestions, then catalog), Stratum::Normal, score = round(usage * 1000).
//   Order: usage desc, title asc, plugin id, key. Used items lead; unused items follow by title. Cap: limit.
// - Non-empty query: order by stratum (Suggested > Latched > Normal > Typo), score desc, title char count asc,
//   title asc, plugin id asc, key asc. Cap: limit.
//   Nucleo matches title (full score) and keywords (score / 2). Other non-matches drop, except typo hits below.
//   Boosts on the Nucleo scale: frecency = clamp(round(12 * log2(1 + usage)), 0, 48), and 0 if usage <= 0.001;
//   affinity = clamp(round(36 * log2(1 + effective)), 0, 60), and 0 if effective <= 0.01. Resolve affinities once per query.
//   Suggested: always kept. Score = matched.unwrap_or_default() + frecency boost. No affinity boost.
//   Latched/Normal: a Nucleo hit, Latched iff effective affinity >= 1.85 (AFFINITY_LATCH_THRESHOLD).
//   Score = match + frecency boost + affinity boost.
//   TypoSwap (Normal): one term, 5+ chars. One adjacent swap of distinct chars in the lowercased query equals
//   the lowercased title prefix of query length. Score = 12 * len + both boosts.
//   TypoOsa1 (Typo): one term, 4+ chars. OSA distance <= 1 between the lowercased query and the lowercased title,
//   its prefixes of length query_len - 1..=query_len + 1, or alphanumeric words of 4+ chars (full word or prefix).
//   Fires only if no higher stratum hit. Score = frecency boost only. Cap: limit.min(2) (MAX_TYPO_RESULTS).
// - Attention changes nothing. Stratum, match, score, boosts, order, tie-breaks, and limit all ignore it.
// - Identical inputs give identical output.

// frecency
struct Decayed { score: f64, at_unix_secs: u64 }  // private; persisted per entry
pub struct FrecencySnapshot { /* usage: HashMap<ItemRef, f64>, affinity: HashMap<String, HashMap<ItemRef, f64>> */ }
// FrecencySnapshot: usage(item); query_affinities(q) (exact scores, plus prefix credit at qlen >= 3:
//   score * 2^-extra * 0.5 from longer stored queries starting with q, max per item); affinity(q, item);
//   is_latched(q, item) at >= 1.85. FromIterator and From<[(ItemRef, f64); N]> build usage-only snapshots.
// Frecency::load(path): a missing, corrupt, or unknown-version file gives empty history. Load never panics.
//   Load enforces the entry caps below on the in-memory maps, deterministically.
// record(item, query: Option<&Query>, now): decay, then add 1.0 (below). Record clears the snapshot cache
//   and enforces the same caps after the update.
// pending_save(): serializes v2 JSON; PendingSave::write writes it through write_atomic_private.
//   The newest sequence wins. snapshot(now): scores at now.
// snapshot_shared(now): an Arc snapshot cached per 60s bucket until the next record.
// Global usage: 10-day half-life (GLOBAL_HALF_LIFE_SECS = 864_000), decay before each increment.
// Affinity: 30-day half-life (2_592_000s), cap 8.0 (AFFINITY_SCORE_CAP). Record only if the trimmed,
//   lowercased query has 2..=32 chars (AFFINITY_MIN_CHARS..=AFFINITY_MAX_CHARS). Competing items under the
//   same or a longer stored query starting with it decay to now and multiply by 2^-1.5 first; prune scores
//   <= 0.0 or non-finite and empty maps. Shorter stored queries stay untouched. Then increment the chosen item.
// Disk: <data_dir>/frecency.json, version 2, nested query -> item -> Decayed. Load migrates v1
//   {count, last_used_unix_secs} entries to Decayed { score: count as f64, at_unix_secs: last_used_unix_secs }.
//   V1 affinity starts empty. In-memory and persisted maps hold at most 1,024 usage entries
//   (MAX_USAGE_ENTRIES) and 2,048 affinity pairs (MAX_AFFINITY_ENTRIES), kept by decayed value; ties break
//   on key. On Unix, the history write sets mode 0600 before writing any bytes. Stored queries stay private.
// Scores depend only on now. Clock rollback gives age 0.
```

## shell (slice 1)
- Config: `~/.config/sigil/config.toml` (Linux: $XDG_CONFIG_HOME) with `hotkey = "alt+space"` default
  (cmd+space conflicts with Spotlight). Missing file => defaults. Parse errors => defaults + an error item in results.
- Data dir: macOS `~/Library/Application Support/sigil`, Linux `$XDG_DATA_HOME/sigil`. Cache similarly.
- Rune app: windowless accessory host (macOS: menu-bar icon, no Dock icon) + launcher panel window. App icon
  `shell/assets/icon/sigil.png` set at startup (`.icns` and `.svg` sources alongside); Linux app id "sigil".
  A built-in root item "Quit Sigil" (keyword exit) requests quit. macOS: `WindowOptions::launcher_panel()`; Linux: hidden,
  borderless, transparent window (as in rune examples/launcher). Global shortcut toggles show/hide and places the
  panel near top-center of the display under the pointer. Hide on blur and on Escape (Escape closes the action
  panel if open, else hides).
- macOS only: the menu-bar menu is **Show Sigil** (with the current main shortcut when one is available),
  **Settings…**, **Show in Finder** (revealing the bundle the running process actually came from), and
  **Quit Sigil**. Closing Settings hides it; Sigil keeps running. A manual Finder/Spotlight open starts
  Sigil and shows the launcher when stopped; while running it shows/focuses the launcher and preserves
  the current query. Launch-at-Login and update relaunches start quietly in the background. The global
  shortcut toggle is unchanged.
- Root UI: search text_input (focused on show), results via `El::virtual_rows`, selection by ItemRef (survives
  refreshes), Up/Down move selection, Enter runs primary action, Cmd+K toggles an action list for the selected item
  (Up/Down/Enter inside it), each action's Shortcut also triggers it while the panel is open.
- Row attention is display-only: a gold badge for `Important`, blue for `TimeSensitive`, red for `Critical`. The
  badges stay still; only the row background sweeps synchronize across attention rows on one synced 2 s cycle,
  peaking at 10% tint in the level's colour. With reduced motion there is no sweep; a static tint is shown.
- Search runs off the UI thread through core `Latest` + `Registry::search_job`, re-run when query changes or when
  catalogs version changes.
- Effects: Open -> Rune open_path; OpenUrl -> open_url; Reveal -> reveal_path; Copy -> clipboard write + HUD
  "Copied"; Paste -> slice 1: copy + HUD "Copied (paste not yet supported)"; Hud -> transient toast;
  OpenCommand -> HUD "Not yet supported" (view stack is slice 2). Run::Plugin -> Registry::perform, then execute
  the returned effects; Outcome::Push -> HUD "Not yet supported". Open/OpenUrl/Reveal/Paste hide the panel; Copy
  hides after HUD. At activation, the shell applies the frecency gates. It reads hit sensitivity,
  `hit.stratum`, and Streamer state, captures the root query text, and records global usage plus affinity.
  Sensitive hits record nothing and get no boosts. Suggested hits and hits activated in Streamer mode record
  global usage only (query = None). Calendar, update, login, and quit hits record nothing. Synthetic shell
  config-error rows record nothing. The shell stores eligible queries only in `frecency.json`.
- Headless: a deterministic scene (e.g. `--scene fixture`) that registers a fake plugin with fixed items so
  `--snap` and `--script` produce stable output without scanning the real machine.
- Event::PanelShown dispatched to subscribers each time the panel opens.

## plugins/apps (slice 1)
- `Apps::new(roots: AppRoots)`, `AppRoots::platform_default()`; `AppRoots::from_dirs(Vec<PathBuf>)` for tests.
- start(): scan on a background thread via host.spawn, publish. Subscribes to PanelShown; rescans when the last
  scan is older than 60 s.
- macOS: `*.app` bundles in /Applications, /Applications/Utilities, /System/Applications,
  /System/Applications/Utilities, /System/Library/CoreServices/Applications, ~/Applications, plus the explicit
  bundle /System/Library/CoreServices/Finder.app. The scanner never descends into bundles and never scans
  /System/Library/CoreServices itself. Title = bundle folder stem.
  Key = bundle path. Icon::App(path). Primary: "Open" Effect::Open(path). Extra: "Show in Finder" Reveal (cmd+enter),
  "Copy Path" Copy (cmd+shift+c).
- Linux: XDG `applications/` dirs ($XDG_DATA_HOME, $XDG_DATA_DIRS), `*.desktop` (recursive, desktop-file-id rules:
  subdir separators become '-'; earlier dirs shadow later ids). Parse [Desktop Entry]: Type=Application required;
  skip NoDisplay=true / Hidden=true; Name (unlocalized), GenericName as subtitle, Keywords (split ';') + Exec
  basename as keywords, Icon -> Icon::Themed (or Icon::File for absolute paths). Key = desktop file id.
  Primary "Open" = Run::Plugin(Payload(desktop file path)); perform() runs `gio launch <path>` (fallback
  `gtk-launch <id>`) detached, returns Outcome::Done(vec![]) or HUD on failure. Extra: "Copy Path".
- Duplicate titles allowed; dedupe by key only.
## Review-round decisions (slice 1, approved by root)
- Panel dismissal is decided once per executed action over the WHOLE effect list: strongest dismissal wins
  (Open/OpenUrl/Reveal/Paste/Close => hide now; Copy => hide after HUD; Hud/OpenCommand => stay), last message wins.
- Item keys starting with "command/" are reserved for registry command items; Host::publish and suggestions with such
  keys are dropped (debug log). search() dedupes by ItemRef (suggestion wins over catalog).
- Frecency save happens off the UI thread (serialize on UI thread, write+fsync+rename in a worker; latest write wins).

## Slice 2+ requirements recorded (not in slice 1)
- Clipboard history: retention configurable by age and count (default max_age 30 days, optional max_entries; whichever
  hits first prunes); images stored on disk (PNG in plugin data dir, metadata in SQLite); skip concealed/transient
  pasteboard types; configurable ignore-list of app bundle IDs.
- Clipboard INCOGNITO MODE (user request 2026-12-18): a toggle (command + menu bar item + optional hotkey). While on,
  new clipboard entries are still captured and usable in history, but are held in memory only (never written to
  SQLite/disk) and visibly marked; turning incognito off (or quitting the app) discards them automatically.
  Entries captured before incognito are unaffected.
- Shell: clipboard writes made by Sigil itself must not be re-captured by clipboard history; honor Clip.concealed.
- Search: suggest() of slow (network) plugins must not delay catalog hits (deliver catalog hits first or per-plugin Latest,
  with cancellation of superseded work).
- Script headers: accept both @raycast.* and @sigil.* (@sigil wins on conflict). GIF provider: decide later (provider trait). Linux paste: copy only in v1.
- Clipboard DEDUP (user request 2026-12-18): one entry per identical content. Identity = exact text bytes; images by
  hash of decoded pixels; files by the same path list; source app and timestamps ignored. Re-copying identical content
  updates the existing entry's last-used time to now and moves it to the top (no new row). Using an entry from history
  (paste/copy from Sigil) also bumps it. During incognito, saved entries are never touched: an incognito copy
  that matches a saved entry becomes/updates a separate in-memory incognito entry (deduped only against other
  incognito entries) and disappears when incognito ends.

## plugins/devtools

- One plugin, `devtools`. In `[plugins.devtools]`, `enabled` controls the suite. The booleans
  `uuid`, `jwt`, `timestamp`, `url`, `json`, `base64`, `case`, and `message` each control all
  commands for that tool.
  All switches default to true. Remove the old UUID section manually; there is no migration.
- `[plugins.devtools] ssh_key_path` sets the SSH key for explicit decryption in Dev Tools and
  Clipboard History. Its default, and its value after clearing, is `~/.ssh/id_ed25519`. Text
  accepts an absolute path or a `~/` path; **Browse…** opens a file picker. A changed value
  applies from the next explicit decrypt. Clipboard History uses it even when Dev Tools is disabled.
- Every command includes the `dev` keyword. Disabling a tool removes all its commands.
- Generate UUID v4 (Random) or v7 (Time-ordered). Enter pastes; Cmd+Enter copies. Each action generates
  one fresh lowercase, hyphenated UUID. Keep the `uuid` and `guid` keywords plus `v4`/`random` or `v7`/`time`/`sortable`.
- Six live commands, each with its own keywords:
  - `jwt` **Inspect JWT** (decode, token, claims). Inspect locally without verifying the signature.
  - `timestamp` **Convert Timestamp** (unix, epoch, date, time).
  - `url` **Inspect URL** (parse, uri, query, link).
  - `json` **JSON** (format, pretty, beautify, indent, minify, unformat, compact, compress, validate, check,
    lint, stringify, escape, quote, unstringify, unescape, unquote, Format JSON, Minify JSON, Validate JSON,
    Stringify JSON, Unstringify JSON).
  - `base64` **Base64** (b64, encode, decode, Encode Base64, Decode Base64).
  - `case` **Convert Case** (camel, snake, kebab, pascal, uppercase, lowercase).
- `message` **Encrypt or Decrypt Text** (encrypt, decrypt, age, secret, github). The `message`
  toggle gates this one command. It is not one of the six live commands.
- JSON validates up to 64 levels of nesting. Scalars show only **Minified JSON**, preceded by
  **Unstringified text** for strings. Objects and arrays show **Formatted JSON · 2 spaces**, **Minified JSON**,
  **Formatted JSON · 4 spaces**, **Formatted JSON · tabs**, **Sorted keys**, then **Stringified JSON**.
  Omit **Sorted keys** when identical to the two-space result. Omit rows over 256 KiB; **Minified JSON**
  is always present. Formatting and minification change only whitespace outside strings, preserving numeric
  spelling, string escapes, duplicate keys, and key order.
- Base64 shows **Decoded text** first for nonblank input that decodes to clean, nonempty UTF-8. Encode the input as
  **Standard**, **Standard (unpadded)**, **URL-safe**, and **URL-safe (unpadded)**.
- `View::detail_language(key)` returns `Some("json")` for JSON results (including unstringified text only when it is valid JSON), decoded JWT header and claims objects, and their nested object and array fields. Scalar JWT fields stay plain.
  Highlighting and line wrapping leave copied and pasted text unchanged.
- Live views accept up to 64 KiB of multiline input. On open, load nonempty clipboard text within that limit
  only if the user hasn't typed and the text meets the tool's criteria. Otherwise leave the input alone.
  In the fixed 60 px command bar, select single-line text and collapse multiline text into an inline chip.
  - JWT: valid token.
  - Timestamp: 9–11 digits, 12–14 digits, digits followed by `ms`, or RFC 3339.
  - URL: parses with a host.
  - JSON: valid document starting with `{`, `[`, or `"` after trimming.
  - Base64: at least four characters, decoding to clean, nonempty UTF-8.
  - Case: one line, at most 100 bytes, containing a letter.
- Results update as you type. Every result has a detail pane. Copy and Paste use the exact value.
  On input errors the primary action **Edit Input** (`Effect::EditInput`) opens the multiline input editor, preserving the view and input.
- Show the preview if present, otherwise the value. Inline text must be nonempty, single-line (neither
  `\n` nor `\r`), and non-JSON. Streamer mode masks titles as `<stand-in> ••••••` using only fixed labels.
- Fixed labels (e.g. **UTC**, **Standard**, **Scheme**, **Decoded header**) serve as the stand-in and
  subtitle for inline titles. Otherwise show the label alone as the title and keep the same stand-in.
- Input keys use `key: value` for inline titles or just the key otherwise, with no subtitle. Stand-ins are
  **Header field** for JWT header fields, **Claim** for JWT claims, and **Query parameter** for URL query parameters.
- JWT sections **Header** and **Claims · signature not verified** start with **Decoded header** and
  **Decoded claims** JSON respectively, then one row per field. Previews for `exp`, `iat`, and `nbf`
  show dates, plus expiry status for `exp`. Copy uses the raw number.
- Root activation decides the starting state. Sigil trims the root query and compares it
  case-insensitively. `decrypt` starts local decryption when the complete clipboard text is an
  armored age message; otherwise it opens a focused paste form. `encrypt` opens the combined
  form blank. Any other open merely offers armored clipboard text and preloads no plaintext.
  Passive selection and copying ciphertext never decrypt.
- Streamer mode masks plaintext in the message field and masks decrypted results.
- Size limits: plaintext is at most 1 MiB. Pasted armored age text is at most 4 MiB. Clipboard
  History keeps its existing 1 MiB text capture cap.
- The combined form holds a GitHub username field and a multiline message field. Submitting
  armored age text goes straight to local decryption below, with no username required and no
  GitHub lookup. Submitting plaintext fetches the public `login.keys` resource for that
  username and sends no token. Sigil lists all supported RSA and Ed25519 keys with their
  fingerprints for review. The user confirms that full list together; Sigil offers no per-key
  selector. Sigil encrypts locally with age to all listed keys only after that review and
  confirmation, then copies the armored result.
- Decryption is explicit only. Every explicit decrypt (exact `decrypt`, submitting pasted armor,
  or Clipboard History's **Decrypt Message**) first tries the configured `ssh_key_path` with no
  extra confirmation. On macOS, a stored Settings passphrase is used only when its bound digest
  matches the exact key file. A missing, denied, stale, different-key, or rejected stored
  passphrase falls back to the manual prompt. If the key is passphrase-protected, Sigil prompts
  for the passphrase in a masked field with a path override; a wrong passphrase retries that
  prompt. If the key is missing, unreadable, or does not decrypt the message, Sigil opens an
  editable SSH key-path field prefilled with the configured path and shows an inline error
  there. Manual path and passphrase overrides are temporary and never auto-save. On success
  Sigil decrypts locally, shows readable text, and copies it only on request.
- These flows save no messages and auto-save no passphrases. Only explicit Settings Save stores
  an SSH passphrase, in Keychain (see Settings).

## Toolchain note
The user's environment sets RUSTUP_TOOLCHAIN=1.100.1, which overrides rust-toolchain.toml. Run every cargo command
with `env -u RUSTUP_TOOLCHAIN` so the pinned 1.99.1 is used. macOS compile check from Linux (no linking):
`env -u RUSTUP_TOOLCHAIN CARGO_TARGET_DIR=/tmp/opencode/sigil-mac-check cargo check -p sigil --target aarch64-apple-darwin`
(and the same with `clippy ... -- -D warnings`). Code behind cfg(target_os = "macos") must pass this check.

## Slice 2: plugin screens (view stack) + clipboard history (approved 2026-12-18)

### Shell: view stack
- Effect::OpenCommand(cmd) and Outcome::Push(view) push a View onto a stack above the root search. The search input
  shows the top view's placeholder and its own query; editing calls View::set_query. Escape: close the action panel if
  open, else pop the view (back to root, root query preserved); at root, Escape hides. Backspace on an empty view query also pops.
- Each frame/poll: call top View::poll(); redraw when true.
- After push and each poll, check `View::take_query()` only on the top view. Show returned single-line text fully
  selected or collapse multiline text into an inline chip on `View::multiline_query()` views, then call
  `View::set_query`. Drop queued replacements once the user types.
- `View::multiline_query()` keeps the command bar fixed at 60 px. Single-line input stays directly editable in the bar.
  Multiline input from `take_query()`, paste, or returning from the editor collapses into an inline chip.
  The chip shows the line count and size; clipboard and pasted input also show their source (or `Masked input`
  in streamer mode). Typing replaces the chip with single-line
  text. `Backspace`, `Delete`, or `×` clears it. When unmasked, `Cmd+C` copies the buffer and `Cmd+X` cuts it.
- Multiline views append **Edit Input** (`Cmd+E`, `Effect::EditInput`) to item actions unless already present.
  `Cmd+E`, clicking the chip, or `Effect::EditInput` opens a scrollable monospace editor in the right detail pane
  while the left list updates live. In the single-line bar, `Shift+Enter` inserts a newline and opens the editor;
  on a multiline chip, `Shift+Enter` opens the editor without inserting a newline.
  In the editor, `Enter` inserts a
  newline and `Esc`, `Cmd+E`, or `Cmd+Enter` return to results. In the command bar, plain `Enter` runs the selected action.
- Render Screen::List { sections } with section titles; selection by ItemKey within the view; Up/Down/Enter/Cmd+K and
  action shortcuts work exactly like root (same code path; one selection/action implementation for root and views).
  If View::detail(selected) returns Some, show a split: list left (~40%), detail pane right (wrapped text,
  image via ImageCache for ImageSrc::File, metadata rows). The optional `View::detail_language(key)` hint defaults
  to None (plain text). For `json`, use Rune Kit's `CodeView` with syntax highlighting and line wrapping.
  Masked previews always use plain text.
  Screen::Grid and Screen::Detail: render a "Not yet supported" placeholder for now (emoji slice adds Grid).
- Executing a view item's action: Run::Effect -> same effect executor as root; Run::Plugin(p) -> View::perform(p, host)
  (NOT Registry::perform). Frecency records root hits only, under the activation gates above.
- Panel hide resets the stack to root (next open starts at root) unless opened via a command hotkey.
- Command hotkeys: every Manifest Command with default_hotkey registers a global shortcut that shows the panel
  directly on that command's view. Config override: [hotkeys] table mapping "<plugin>.<command>" to an accelerator
  string, "" disables. The main toggle hotkey stays `hotkey`.

### Shell: clipboard capture
- Register App::on_clipboard_change only if some plugin's manifest subscribes to Topic::Clipboard.
- On change: read the current clipboard into core Clip: text, html, image as PNG bytes (ClipboardImage::png()),
  files, url, offered types. concealed = offered types contain org.nspasteboard.ConcealedType or
  org.nspasteboard.TransientType (also AutoGeneratedType). source_app: macOS = bundle identifier of
  NSWorkspace.frontmostApplication (via rune-objc git dep at the same Rune rev, cfg macos only); Linux = None.
  Then Registry::dispatch(Event::ClipboardChanged(clip)).
- Never capture Sigil's own writes: when the shell writes the clipboard (Copy/Paste effects), remember the
  clipboard revision after the write (rune clipboard::revision()) and ignore change events at or below it.
- Plugin settings: config.toml gets [plugins.<id>] tables; the shell deserializes [plugins.clipboard] into
  sigil_clipboard::Settings (missing => Default) and reports parse errors as an error item like other config errors.

### Shell: paste (macOS)
- Effect::Paste: write the clip to the clipboard, hide the panel, then (macOS) if AXIsProcessTrusted(): after ~60 ms
  post Cmd+V via CGEventPost (key down/up for kVK_ANSI_V with kCGEventFlagMaskCommand) to the HID event tap. The panel
  is non-activating, so the previously frontmost app still has focus. If not trusted: call
  AXIsProcessTrustedWithOptions with the prompt option once per app run and show HUD
  "Copied — grant Accessibility to paste". Linux: copy + HUD "Copied". Platform code lives in shell/src/os/{macos,linux}.rs
  behind one function, e.g. `os::paste_frontmost() -> PasteResult`.

### plugins/clipboard (package sigil-clipboard, plugin id "clipboard")
- Public API: `Clipboard::new(settings: Settings) -> Clipboard`; `#[derive(Deserialize, Default)] Settings {
  max_age_days: u32 (default 30), max_entries: Option<u32> (default None), ignore_apps: Vec<String> (bundle ids) }`
  (serde defaults per field; deny unknown fields).
- Manifest: subscribe Topic::Clipboard; command "history" titled "Clipboard History", default_hotkey "cmd+alt+v".
- Storage: SQLite (rusqlite, bundled) at <data_dir>/history.sqlite3; images as <data_dir>/images/<hash>.png.
  Schema owns: id, hash (unique), kind (text|image|files|url), text, html, url, files (json), image_file,
  source_app, created_at, last_used_at. Schema version via PRAGMA user_version.
- Capture (on_event ClipboardChanged): skip if clip.concealed, if source_app is in ignore_apps, or if empty.
  Caps: text > 1 MiB or image > 25 MiB skipped. Identity hash (sha256): text = exact UTF-8 bytes; image = decoded
  RGBA pixels + width/height (decode PNG with the `png` crate); files = path list in order; url = url string.
  Precedence when a clip has several forms: image > files > url > text (text kept alongside for search/preview).
  If hash exists -> update last_used_at = now (no new row). Else insert. Then prune: delete rows with
  last_used_at older than max_age_days and beyond max_entries (oldest last_used first), deleting orphaned image files.
  Prune also on start().
- INCOGNITO: persisted flag (a small settings row or file in data_dir) so it survives restarts. While on, captures go
  to an in-memory list only (deduped against other incognito entries by the same hash; saved rows are never touched,
  not even last_used_at; images kept in memory, never written). Turning incognito off (or app quit) drops them.
  Root item published via host.publish: "Turn Clipboard Incognito On" / "Turn Clipboard Incognito Off" (title reflects
  state, keywords clipboard, incognito, private), Run::Plugin toggle; re-published on every toggle. HUD confirms.
- View ("Clipboard History", placeholder "Search clipboard…"): sections: "Incognito" (if any, newest first) then
  "History" (by last_used_at desc). Query filters by case-insensitive substring over text/url/file names (images match
  "image"). Items: title = first line of text (trimmed, max ~80 chars) or "Image (WxH)" or file name(s) or url;
  subtitle = relative time; accessories: Tag("Incognito") for incognito entries, Text(source app) if known.
  Icon: Icon::Image(ImageSrc::File(path)) for saved images, else Symbol per kind.
  detail(key): markdown = full text (or url / file list), image = ImageSrc::File for saved images, metadata:
  Source, Type, Size. Image entries only: plus a Filename row iff the original
  Clip.files yields at least one usable basename — the basename(s) only (never directories), as a sensitive
  Metadata row; omit the row when no usable basename exists (never invent a name). Clip text that only duplicates
  the file list (allowing trailing line endings) is stripped from an image entry's markdown; genuinely different
  text and URLs are retained, and the entry still gets its Filename row from Clip.files. Non-image file entries
  keep the full-path file list as markdown and get no Filename row. While a saved image's compact (truncated)
  text has file provenance but the full text has not loaded yet, the preview waits for the full-text comparison
  without showing a path prefix; a genuine caption or URL is restored once that comparison completes.
  Actions: "Paste" (primary) -> Effect::Paste(clip) + bump last_used (bump-on-use; incognito entries bump in memory);
  "Copy" (cmd+enter) -> Effect::Copy(clip) + bump; "Delete" (ctrl+x) -> delete row/image, refresh, stay open;
  "Delete All History" (ctrl+shift+x) -> clears saved + incognito entries, stay open.
  Text and URL entries also have one independent contextual action (Cmd+E):
  **Encrypt for GitHub User…**, or **Decrypt Message** when the entry's full text is an armored
  age message. The action uses the full text, not the truncated preview or search text, and does
  not bump `last_used_at`. Selecting an entry or copying its ciphertext never decrypts it. For
  plaintext it goes straight to a username-only prompt and uses the entry text as the message.
  For armor it tries the configured Dev Tools `ssh_key_path` with no extra confirmation, even
  when Dev Tools is disabled, under the Dev Tools decrypt rules above. It makes no clipboard write before the result is ready. Encryption then copies
  its result. Decryption copies only on request. Encryption and decryption do not delete or
  rewrite the entry. Plaintext already in saved history remains until the user deletes it or
  retention prunes it.
- Threading: on_event runs on the UI thread; do disk work (SQLite writes, PNG decode/hash, image file writes) via
  host.spawn and wake the view (host.wake) when done; keep a single DB connection owned by one worker-side mutex.
  The view reads a snapshot (Arc<Vec<Entry>>) refreshed after each write.
- Tests: dedup (same text twice -> one row, last_used updated, moved to top), image dedup by pixels, prune by age and
  count (+ image files deleted), concealed/ignore skips, incognito (memory only: DB untouched, no files; matching a saved
  entry leaves it untouched; off drops entries; flag persists), bump on Paste/Copy, delete, query filtering,
  sections order. Use an injectable clock and temp dirs.

### Streamer mode (user request 2026-12-18; Sigil-wide)
- Purpose: hide sensitive content on screen (e.g. while streaming). One global mode owned by the SHELL; plugins only
  mark items sensitive.
- Core: `Item.sensitive: Option<String>` — None = normal; Some(label) = sensitive, where label is the safe stand-in
  title shown when masked (e.g. "Text", "Image", "Link", "Files"). Builder `Item::sensitive(label)`. New
  `Effect::ToggleStreamerMode` (shell flips the mode). Nothing else in core knows about streamer mode.
- Shell state: `streamer: bool`, persisted in the shell's data dir (survives restarts until turned off).
- Toggle: the built-in shell plugin (id "sigil") publishes a root item "Turn Streamer Mode On" / "Turn Streamer
  Mode Off" (keywords streamer, privacy, mask, screen share) whose primary action is Effect::ToggleStreamerMode; the
  shell republishes it when the mode changes. No HUD on toggle (user decision 2026-12-18: the footer badge is enough).
  While on, show a small "Streamer" badge in the panel footer.
- Masking while on: a sensitive item's title renders as its label followed by "••••••"; subtitle (time) and
  accessories stay (they're not sensitive by contract — plugins must not put content there); icon becomes a generic
  symbol tile (no image thumbnails); the detail pane shows "Hidden in streamer mode" instead of markdown/image.
  In a masked item preview, public metadata rows stay unchanged; a sensitive Metadata row keeps its key and
  geometry with its value replaced by bullets.
- Search stays enabled in streamer mode (user decision 2026-12-18, replacing the earlier "search disabled" rule):
  queries still filter sensitive items, and matching items stay masked. The shell omits Calendar rows and the calendar Actions picker entirely.
- At activation, Streamer mode records global usage only (query = None). No affinity and no search text
  reach `frecency.json`. Sensitive items record nothing.
- Query masking (user decision 2026-12-18): while streamer mode is on, in any view whose screen contains sensitive
  items, the search field renders the typed query as "•" per character (input, caret and editing still work; the real
  text is still sent to set_query). Root search text stays visible.
- Hold to preview: while streamer mode is on, press and hold Alt (Option on macOS) alone to show only the
  selected sensitive item's hidden preview in the active view, including its sensitive metadata values.
  Sensitive rows and masked queries stay masked.
  Require a fresh physical press while the preview is eligible. Holding Alt as part of the opening shortcut
  never starts a preview. Release, other input, navigation, a mode or selection change, hiding the panel,
  or loss of focus ends the hold. Pointer presses anywhere and wheel scrolling outside the preview count
  as other input. Passive pointer movement and scrolling inside the preview to read long clips keep
  the hold active. Showing a preview again requires another press.
- Actions (Paste/Copy) still work on masked items.
- Auto-enable while the screen is shared/recorded: LATER slice (best effort, macOS detection research needed).
  Related idea for later: Rune's WindowSpec::exclude_from_capture to hide the panel from capture entirely.
- Clipboard plugin: every history entry (saved and incognito) is sensitive with label by kind: "Text", "Image",
  "Link", "Files". In streamer mode, Clipboard History uses a secure search field from the moment it
  opens, even when history starts empty or a query matches nothing.
- Plaintext in the Dev Tools message field and decrypted text from Dev Tools or Clipboard
  History are sensitive readable text. Streamer mode masks both. The user can still request a
  copy of decrypted text while it is masked.
- At a fixed window size, Clipboard History keeps the same preview bounds and metadata position for
  short and long text, files, images, and URLs, whether masked or visible. Overflow scrolls within
  the preview, and images scale to fit. History reserves capacity for four metadata rows (the three public
  rows plus Filename) across all selections, so omitting Filename or masking it never moves the card or
  the public rows.

### Slice 2 review decisions (root)
- Config is parsed per section: an error in one section (e.g. [hotkeys]) must not reset others. If [plugins.clipboard]
  fails to parse, clipboard capture is disabled for the run (privacy: never fall back to defaults that drop ignore_apps)
  and an error item explains why. Unknown [plugins.<id>] tables (no registered plugin with that id) are config errors.
- Concealed detection is the shell's job only (Clip.concealed); also treat MIME x-kde-passwordManagerHint (value
  "secret") as concealed. The shell does not capture Clip.custom (left empty); HTML over 1 MiB is dropped (plugin).
- Clipboard storage privacy: data dir 0700, DB and image files 0600 (unix), PRAGMA secure_delete=ON, atomic image writes
  (temp + rename). One retention/prune implementation used at start, after capture, and on PanelShown/view open;
  incognito entries are also bounded by max_entries and age.
- Known limitation (accepted): a clipboard change whose asynchronous read completes after incognito is toggled off is
  stored under the new mode. Toggling requires opening the panel and choosing the item, far longer than a read.
- Resolved in slice 3: Copy/Paste of a saved image reads the PNG on a worker and delivers the effect with Host::emit.

## Slice 3: emoji, quicklinks, script commands (approved 2026-12-18; GIFs are slice 4)

### Core additions
- `Screen::Form(Form)`: `Form { fields: Vec<Field>, submit_title: String }`,
  `Field { id: &'static str, label: String, value: String, placeholder: String, error: Option<String>,
  kind: FieldKind }`,
  `FieldKind { Text, Password, Multiline, Dropdown(Vec<(String /*value*/, String /*label*/)>) }`.
  View methods (default no-ops): `fn set_field(&mut self, id: &str, value: String)` and
  `fn submit(&mut self, host: &Host) -> Outcome` (default Done(vec![])). The view owns field values and errors.
- `Item.arguments`: ordered inline inputs for the root primary action (default empty). `FieldKind: PartialEq + Eq`.
  `Registry::perform_with_args` forwards the payload and positional values to `Plugin::perform_with_args`,
  which defaults to `perform`.
- Async effects: `Host::emit(&self, effects: Vec<Effect>)` callable from any thread; delivered to the shell, which
  executes them on the UI thread with the normal dismissal policy. Implemented through a new `Services` method with a
  default no-op body so existing test fakes keep compiling: `fn emit(&self, plugin: PluginId, effects: Vec<Effect>) {}`.

### Shell additions
- Render `Screen::Grid { columns, sections }`: square cells, big icon (Icon::Emoji drawn as a large glyph), selected
  cell highlighted, the selected item's title shown in the footer; arrows move in 2D (Left/Right within row, Up/Down
  by `columns`), Enter/⌘K/shortcuts work through the existing single selection/executor path.
- Render `Screen::Detail(Detail)` (markdown as wrapped text, metadata rows; used by script fullOutput).
- Render `Screen::Form`: one labelled input per field (Password = secure input, Dropdown = cycling picker with
  Left/Right or a popup), Tab/Shift-Tab move between fields, the first field focused on push, Cmd+Enter (and Enter on
  the last field other than a `Multiline` field) calls `View::submit`; field errors shown under each field.
  `Multiline` is a multiline text field:
  Enter inserts a newline and Cmd+Enter submits. Tab or Enter in the preceding text field moves focus into it.
  Streamer mode renders it as secure input.
- Root search: show the selected item's arguments as pills beside the query in the search bar.
  - Tab/Shift+Tab cycle through the query and pills. With a search pending, Tab defers focus to the first
    argument of the fresh result (`SearchState::FocusArgs`). Backspace on an empty pill steps back.
    Escape from a pill clears values and focuses the query. Up/Down move through results unless a menu is open.
  - Focus or click a dropdown to open a popup anchored to its pill. Up/Down move the highlight; click or Enter
    selects and closes, Tab selects and advances, Escape cancels. Left/Right cycle choices when closed
    (including "None" for optional dropdowns).
  - Enter marks empty required pills with `ERROR_BORDER` and focuses the first missing one, or submits the
    primary action with `Registry::perform_with_args`. Secondary actions skip argument validation and collection.
  - Catalog refresh preserves values and focus only for the same `ItemRef` and equal argument descriptors.
    Clear inline values on selection change, view push, panel hide or submission. Mask passwords with Rune
    `TextEdit::set_secure(true)`; keep raw passwords out of accessibility. Argument values never enter
    frecency. Only gated root search text may enter it.
- Async effects: drain `Services::emit` in poll and execute. A HUD while the panel is hidden shows in a small
  non-activating overlay toast near the bottom-center of the active display for ~1.5 s (Rune App::overlay /
  OverlaySpec; see examples/background HUD). If overlays are unavailable (some Linux compositors), drop it.
- Register the three new plugins with their settings from [plugins.emoji], [plugins.quicklinks], [plugins.scripts].

### plugins/emoji (package sigil-emoji, id "emoji")
- Data: the `emojis` crate (names, shortcodes, groups, skin-tone variants). Settings: `skin_tone`
  ("default" | "light" | "medium-light" | "medium" | "medium-dark" | "dark", default "default").
- Command "pick" titled "Search Emoji", default_hotkey "ctrl+cmd+space". View: Screen::Grid with 12 columns;
  sections: "Recent" (up to 24, by recency of use, persisted in <data_dir>/recent.json) then one section per group
  in Unicode order. Query filters by name/shortcode/keywords (case-insensitive; all words must match); with a query,
  show a single "Results" section ranked (exact name/shortcode first, then prefix, then contains).
- Item: key = emoji string (with skin tone applied), title = name, icon = Icon::Emoji, actions: Paste (primary),
  Copy (cmd+enter), Copy Name (cmd+shift+c). Paste/Copy record usage for Recent.
- Root search: suggest() returns up to 8 emoji items when the query starts with ":" (e.g. ":fire") or ends with
  " emoji" (e.g. "fire emoji"), using the same matching; nothing otherwise.

### plugins/quicklinks (package sigil-quicklinks, id "quicklinks")
- Sources (both shown): config `[plugins.quicklinks] links = [{ name, url, keyword?, icon? }]` (read-only in-app)
  and app-created links stored in <data_dir>/links.json (editable). Both sources are shown, even with equal names;
  config links carry Accessory::Tag("Config").
- URL template: `{query}` placeholder (percent-encoded when substituted). Root item per link: title = name,
  subtitle = url (template), primary "Open" (Effect::OpenUrl) — if the url has {query}, Enter with no argument pushes a
  Form asking for the query, then opens. suggest(): "<keyword> <text>" (or "<name> <text>" when no keyword) returns the
  link with text substituted as a ready-to-open item. Extra actions: "Copy URL" (cmd+shift+c); for app-created links
  "Edit" (cmd+e, pushes the form prefilled) and "Delete" (ctrl+x).
- Command "create" titled "Create Quicklink": Form with Name, URL, Keyword (optional). Validation: name non-empty,
  url parses as http(s) (or any scheme with ://) after substituting a sample query, keyword has no spaces and is unique
  across links. Submit saves (atomic write) and republishes; HUD "Quicklink saved"; pops back to root.

### plugins/scripts (package sigil-scripts, id "scripts")
- Directories: ~/.config/sigil/scripts (scanned only if it exists; never created) plus
  `[plugins.scripts] extra_dirs = [...]`. Rescan on PanelShown when older than 30 s. Only executable regular files.
- Metadata: comment lines (`#`, `//`, `--`) of the form `@raycast.<key> <value>` or `@sigil.<key> <value>`
  (@sigil wins on conflict) in the first 64 lines. Keys: schemaVersion, title (required), mode (silent | compact |
  fullOutput | inline | list), packageName (subtitle), icon (emoji, or path relative to the script), description,
  argument1..argument3 (JSON {type: text|password|dropdown, placeholder, optional, percentEncoded, data:[{title,value}]}),
  needsConfirmation (true/false), currentDirectoryPath, refreshTime (inline mode; min 10s, e.g. "1m").
  On text arguments, legacy `"secure": true` means `"type": "password"`. Scripts without a title are skipped (logged).
- Publish argument1..argument3 in order on `Item.arguments`. Run collects them in root search.
  `Scripts::perform_with_args` rejects count mismatches, empty required values and unknown dropdown values
  before launch. Percent-encode each value marked `percentEncoded`; preserve empty optional slots in $1..$3.
- Running: Enter launches directly unless `needsConfirmation: true`, which pushes a zero-field "Run?" Form
  (submit "Run") with the prepared arguments held for confirmation.
  Process: argv = [script, args...], cwd = currentDirectoryPath or the script's dir, stdin null, timeout 60 s (kill),
  run on host.spawn; results delivered with host.emit.
  - silent: Close immediately; on finish, HUD with the last non-empty stdout line (or "Script failed: <code>").
  - compact: same as silent (HUD with last line).
  - fullOutput: push a Detail view that streams stdout+stderr (poll) with metadata (exit code, duration).
  - inline: the root item's subtitle shows the first output line, refreshed every refreshTime while the app runs
    (only for argument-less scripts).
  - list (Sigil extension): stdout JSON `{ "items": [ { "title", "subtitle"?, "icon"?, "actions": [ {"title",
    "open_url"|"open_path"|"copy"|"paste": string } ] } ] }` -> push a List view of those items (first action primary).
    Invalid JSON -> Detail view with the parse error and raw output.
- Root item: title, subtitle = packageName or description, icon, actions: Run (primary), Show Script in Finder
  (cmd+enter, Reveal), Copy Path (cmd+shift+c).

### Clipboard image previews (user request 2026-12-18)
- Core: `ImageSrc::Bytes { id: u64, data: Arc<[u8]> }` — an in-memory encoded image (PNG etc.); `id` is a stable
  content hash used as the shell's image-cache key.
- Clipboard: saved images keep ImageSrc::File; incognito images (memory only) use ImageSrc::Bytes for both the row
  thumbnail and the detail preview. Streamer mode still masks both.
- Saved rows use thumbnails up to 96 px on the longest side from `<data_dir>/thumbnails/<hash>.png`, alongside
  the `images/` directory. At startup, Clipboard publishes history after pruning without waiting for cached
  PNGs to decode. It validates thumbnails in the background and attempts to regenerate missing or invalid ones.
  Rows use the original image path until the thumbnail passes validation and fall back to the original if
  the thumbnail disappears or Rune fails to decode it. Deleting, clearing or pruning history removes originals
  and thumbnails, even if the thumbnail directory was unavailable at startup and restored before deletion.
- Detail previews always use the original. For row fallback and neighboring preview warmup, the shell borrows
  the original path via `View::original_image` without building detail content. Clipboard indexes only visible
  saved images by item key for constant-time lookup.
- Shell: render ImageSrc::Bytes via Rune ImageCache::load_keyed/load_scaled (row icon and detail pane). Row thumbnails
  for image items render at the full icon slot with Fit; the detail pane shows the image at up to the pane width.
  When a history image preview's markdown is empty, the image fills the whole preview card with Fit, uncropped.
  Headless evidence must include a clipboard scene with a saved image entry and an incognito image entry.

### Slice 3 review decisions (root)
- Core: shared `sigil_core::write_atomic(path, bytes) -> io::Result<()>` (sibling temp with collision retry,
  sync_all, rename, cleanup on failure) extracted from frecency; frecency keeps its ordering guard. All plugin
  persistence uses it. `View::set_query` gets a default no-op.
- Core: `Effect::SensitiveHud { text: String, masked: String }` — shown as `text` normally and as `masked` while streamer
  mode is on. Scripts use it for any HUD containing script output (masked: "Script finished" / "Script failed (<code>)").
- Shell async-effect safety: an "action generation" increments on every executed action and on every user-initiated hide
  or show (Escape, blur, hotkey toggle) but NOT on hides caused by the action's own effects. Emitted effects other than
  Hud/SensitiveHud are dropped when the generation changed since the last executed action. While an action's work is
  pending with no immediate feedback, nothing extra is required (plugins may emit a HUD themselves).
- Shell: replacing a HUD keeps the strongest pending dismissal; the hidden-panel toast is hidden when the panel shows;
  streamer toggle save failure turns the mode on in memory anyway and shows HUD "Streamer mode on (not saved)" (no HUD on
  successful toggles); Detail is not cloned per frame.
- Scripts: kill the whole process group with killpg (libc) on timeout, output cap, and after normal exit; reader threads
  must not leak (cancellable reads, joined); fullOutput keeps only the last ~256 KiB with a "…truncated" marker and wakes
  at most every ~50 ms; expand a leading "~" in currentDirectoryPath and report a missing working directory distinctly;
  follow symlinks to regular executable files; inline timers revalidate the file and header before each run and stop
  when it changed or needs confirmation; HUD-only modes don't allocate the output channel.
- Quicklinks: config links keyed by index ("config:<index>"), not name.
- Clipboard: incognito row icons use a small in-memory thumbnail (separate Bytes id); full bytes only for the detail pane.
- Accepted: recency bump happens when the saved image file is read, even if the later clipboard write fails (rare,
  visible as a HUD; recency is only a ranking hint).

### Scripts manual-run revalidation (slice 3 follow-up)
- Manual runs revalidate the script (symlink target, regular executable, file stamp, header) at activation
  and confirmation submit. The worker revalidates before spawning, including the SHA-256 content fingerprint.
  If the script changes, the plugin cancels the run, republishes the catalog, and shows the HUD
  "Script changed — run it again".
- Accepted: the script still executes by path after validation, so a concurrent swap in that instant runs unchecked
  content. The scripts dir is user-owned; anyone who can write there can already run code as the user.
- Accepted (low): a background rescan that read the old file can briefly republish stale metadata after a manual
  revalidation updated it; execution stays protected, the user may need one more retry.

## Slice 4 — GIF search (Klipy) — approved 2026-12-18
- Crate `plugins/gif` (`sigil-gif`), plugin id "gif". Command "Search GIFs" (grid view, no default hotkey; overridable
  via [hotkeys] "gif.search"). Root suggestion: query "gif <terms>" (case-insensitive prefix "gif ") suggests one item
  "Search GIFs for “<terms>”" whose action pushes the grid view with the terms prefilled.
- Provider: Klipy only (https://api.klipy.com/api/v1/{app_key}/gifs/search?q&page&per_page&customer_id&locale&content_filter,
  and .../gifs/trending). Behind a small `Provider` trait so tests use a fake; no other providers now.
- Settings ([plugins.gif], deny_unknown_fields): api_key (Option; fallback env KLIPY_API_KEY), content_filter
  (off|low|medium|high, default medium), locale (Option, ISO alpha-2), cache_max_mb (default 200). No key → the view shows
  one item "Add a Klipy API key" with an action that copies the config snippet; no network calls.
- customer_id: random UUID v4 generated once and stored in the plugin data dir; never derived from user data.
  No share/report tracking calls (user decision).
- Empty query: section "Recent" (locally stored recently used GIFs, max 50, write_atomic, persisted off the UI thread)
  then "Trending". Non-empty query: one "Results" section. per_page 24; load the next page when selection reaches the
  last row (dedupe by slug).
- Requests: 300 ms debounce, all network on host.spawn workers, stale responses (query changed) dropped, in-memory
  LRU of query → results (~50 queries). HTTP: ureq with rustls (approved dependency), 10 s timeout. Network/HTTP errors
  → a single error item in the view (e.g. "Klipy request failed (429)"), never a panic.
- Previews: for each result download the smallest animated preview (prefer small gif/webp) on workers, ≤ 6 concurrent,
  in-memory cache; emit as Icon::Image(ImageSrc::Bytes{id: hash(slug+variant)}) and wake the view when they arrive.
  Grid cells show a placeholder until loaded. Detail pane (selected) shows the larger animated preview.
- Actions: Enter = Paste GIF; ⌘↵ = Copy GIF; ⌘⇧C = Copy URL. Paste/Copy download the full GIF on a worker into the cache
  dir (macOS ~/Library/Caches/sigil/gifs, Linux $XDG_CACHE_HOME/sigil/gifs; LRU-evicted to cache_max_mb), then
  host.emit a Clip { files: [path], custom: [("com.compuserve.gif", bytes)] plus image/gif, url } (Paste or Copy).
  The action itself returns an empty Outcome::Done (panel stays as is) and the worker emits the Paste/Copy effect;
  on failure it emits Hud("Couldn't download GIF"). A successful use records the GIF in Recent. Cache dir comes from
  the platform cache dir (dirs crate) unless injected by tests.
- Attribution: the GIF view shows "Powered by KLIPY" (footer/section subtitle).
- Streamer mode: GIFs are not sensitive. Linux: copy only (paste falls back to copy, as elsewhere).
- Headless evidence: shell fixture uses a fake provider with local animated GIFs: grid with previews + detail,
  no-key state, error state.

## Quicklinks: config-link editing and placeholders — approved 2026-12-18
- Edit (⌘E) and Delete (⌃X) work for config links too: the plugin rewrites config.toml with toml_edit (preserves
  comments/formatting; handles both `links = [{…}]` and `[[plugins.quicklinks.links]]`), persisted with write_atomic off
  the UI thread. Before writing, re-read the file and check the entry at the link's index still has the name+url the app
  loaded; otherwise don't write and HUD "config.toml changed — reopen Sigil". On success update the in-memory
  catalog and republish (no restart). The config path is passed by the shell: `Quicklinks::new(settings, config_path)`.
- Placeholders use braces, as in `{query}`. Each value is URL-encoded by default; `| raw` inserts it as-is:
  - `{query}` = shorthand for `{argument name="query"}` (back-compatible).
  - `{argument name="x" default="…"}` — each distinct name is one form field (in first-appearance order, prefilled with
    default); repeated names share a value. Exactly one argument → root keyword "kw rest" fills it directly; more than
    one → keyword opens the form prefilled with the rest as the first field.
  - `{clipboard}` — current clipboard text (empty if none/non-text), read via core `Host::read_clipboard_text`.
  - `{date}`, `{time}`, `{datetime}` with optional `format="<strftime>"` (defaults %Y-%m-%d, %H:%M, %Y-%m-%d %H:%M),
    local time zone, injectable clock.
  - `{uuid}` — fresh v4 per expansion.
  - Unknown placeholder or malformed braces → the editor rejects the URL with an error naming it; config links with
    them show an error item instead of being dropped silently.
- Core: `Services::read_clipboard_text(&self, reply: Box<dyn FnOnce(Option<String>) + Send>)` (default: reply(None)),
  wrapped by `Host::read_clipboard_text`. Shell implements it with Rune's clipboard read; the reply runs off the UI
  thread. Quicklinks that need the clipboard return Outcome::Done and emit OpenUrl after expansion (action-generation
  rule applies).

## Theme
- The launcher, Settings, menus, toasts and meeting reminders use the active theme's named colours and geometry
  from `shell/src/theme.rs`. Keep text contrast at least 4.5:1, including secondary text on selected rows.
  Keep the search field usable at narrow sizes. Decoration must not cover query text, arguments or focus indicators.
- The existing settings store saves optional `theme` and `icon_set` strings under `[appearance]`. Both use the same
  IDs: `cut-glass`, `sigils`, `miniatures`, `graphite`, `occult`, `industrial`, `risograph`, `swiss`, `mon`, `astral`,
  `origami`, `arcane` and `classic`. Missing fields need no migration or startup write.
- Default to Arcane Minimalism (`arcane`). An absent icon override follows the theme. An explicit override stays
  pinned even if it names the current theme. Invalid values warn and use the corresponding default without
  discarding a valid sibling. Classic keeps the previous near-black window, grey selection and amber rail.
- Apply the saved appearance to all windows without restarting plugins, clearing the query or resetting overlay
  lifetimes. Hand edits take effect on Settings reload or restart. A failed write leaves the last saved choice active.

## Icons
- The shell maps `Icon::Symbol(name)` to embedded SVGs in the effective set. Fit each mark in a 28pt slot.
  Classic uses coloured tiles with 18pt white glyphs. Keep the bundled Lucide licence. Cache by set, name and
  raster size. All sets cover every built-in symbol. Unknown names retain the letter fallback.
- Vocabulary: app, update, clipboard, clipboard-off (incognito), emoji, uuid, process, link, link-plus, terminal,
  gif, repo, pull-request, streamer, private (masked item, eye-off), settings, trash, warning, key (credentials),
  cloud, calendar, devtools, hotkeys and appearance. Do not replace native app icons, file icons, emoji or thumbnails.
- Every manifest Command and every plugin item that isn't app/file/emoji/image content sets a Symbol icon (no Icon::None).
- App icons: Icon::App/Themed/File loads are asynchronous; the row must not fall back permanently when the first
  frame has no size yet. Show the fallback while loading and re-render when the image is ready (Rune redraw/wake on
  load), never block the UI thread. Same for ImageSrc::File.
- Favicons: `Icon::Favicon(url)` implemented by the shell: fetch on a worker directly from the link's own origin
  (https://<host>/favicon.ico, then <link rel="icon"/apple-touch-icon> from the page's HTML head, ≤ 256 KiB, 5 s
  timeout) — never a third-party favicon service. Disk cache in Sigil cache dir keyed by host (refetch after
  30 days; failures cached for 1 day), in-memory decoded cache; fallback is the "link" symbol tile. Quicklinks use
  Icon::Favicon(url) unless the link has an emoji icon; templated URLs use the URL with placeholders stripped for the
  host. Streamer mode: favicons are not sensitive.

### Slice 4 view hooks (root decision)
- Core: `View::initial_query(&self) -> String` (default empty) — the shell initializes a pushed view's input from it
  (editable, cursor at end). `View::selected(&mut self, key: Option<&ItemKey>)` (default no-op) — called by the shell
  whenever the selection changes in list or grid layouts (incl. after results change). `View::detail` stays a pure
  getter; the GIF view requests its larger preview and the next page from `selected`.
- Shell: grid layouts may have a detail pane (shown when the view returns Some from detail).
- GIF: an item larger than the whole cache budget fails with the download HUD (accepted).

### Slice 4 review decisions (root)
- Core: `Services::spawn_after(&self, delay: Duration, job)` (default: spawn a job that sleeps then runs) and
  `Host::spawn_after`; the shell backs it with rune::task::spawn_after (single timer thread). GIF debounce uses it.
- {clipboard} never reads concealed/transient/password-manager clipboards (same check as capture) → value None.
- Quicklink favicons only when scheme+authority contain no placeholders (else the "link" tile). Keyword followed only by
  whitespace behaves as no argument.
- Favicon: injective filesystem-safe cache key (e.g. percent/hex of the authority); shared HTTP agent across resolutions with bounded concurrency (2 in-flight, 32 pending);
  HTML fetch reads a truncated prefix (≤ 256 KiB) instead of failing; icon bytes keep the hard cap.
- GIF: clipboard actions prefer hd when its declared size ≤ 25 MiB, else md, sm. Pagination skips pages that are
  empty after dedupe (≤ 3 extra pages per request). A failed page > 1 keeps the grid, keeps `next` for retry and emits
  a HUD. Selection-driven large previews use one detail slot (replaced on selection; stale queued detail jobs skipped)
  with its own byte budget separate from the thumbnail pool. Grid rows don't pin preview bytes beyond the thumbnail LRU;
  thumbnails are requested only for items within ±48 of the selection. Cache-cleanup errors never fail a paste.
  Locale validated as ISO alpha-2 (config error otherwise).
- Accepted: a GIF downloaded for a Paste the user then abandoned may still enter Recent.

- Accepted after recheck: GIF rows hold thumbnail Arcs until the next poll; locale accepts any two ASCII letters;
  the icon repaint test proves eventual rendering via wake, not the pending first frame.

### Tear swarm bug fixes (root, 2026-12-18)
- Clipboard: a use/bump never moves an entry's timestamp backwards (keep the newer of stored vs bump time).
- Quicklinks: favicon only when scheme, userinfo, host and port are all placeholder-free (compare the full authority,
  not just the origin). Config rewrites preserve the file's line endings (CRLF stays CRLF, including unrelated lines).
- GIF: an error on a later page never drops Recent (or other existing sections).
- Shell: a clipboard write superseded by a newer write is not a failure (no "Clipboard write failed"); only the final
  write's result decides feedback. An empty Outcome::Done leaves pending feedback and its dismissal untouched.
- Scripts: a script action payload identifies the exact script revision it was published with (file identity + header);
  performing it after the script changed (even if a rescan already republished) never runs, HUD "Script changed — run it
  again".

### Tear swarm review decisions (root)
- Quicklinks config rewrite: convert only bare LF to CRLF for CRLF files (never touch existing \r\n), keep the file's
  original terminal-newline state, and re-parse the staged output before renaming (a parse failure aborts with an error
  HUD; the original file stays). Mixed-ending files take the first line's style (accepted).
- Scripts revision identity includes a content fingerprint of the file (not just identity/size/mtime/header).
- Shell capture: the generation check gates only success feedback/paste; a real (non-superseded) failure of the latest
  write always reports (HUD when visible, eprintln otherwise).
- Tests: real-process script tests share one lock around create→spawn (ETXTBSY); no shadow MRU models in emoji/gif
  props (assert observable transitions); fix weak assertions (atomic readers, streamer backspace); remove redundant
  generated cases noted by review; tempfile instead of custom Scratch dirs; #[tear_pbt::test] everywhere.

- Scripts: activation/submit do cheap checks only; the content fingerprint is verified on the worker right before
  spawning. Accepted: one unexplained transient atomic_props failure seen while other crates were mid-edit (no timing-
  dependent assertion found; 19 later runs clean).

## Settings window — approved 2026-12-18
- Separate window (Rune WindowSpec; base on Rune's examples/settings and rune_kit controls), opened by a "Settings"
  command (plugin "sigil", Symbol "settings") and ⌘, in the panel. If Rune can't open windows after startup, create
  it hidden at launch and show/focus on demand. Sidebar: General, Hotkeys, Updates, Appearance, then one page per configurable
  plugin (title + icon), including Apps, Processes, and Dev Tools.
  - General: main hotkey (recorder), streamer mode toggle, launch at login (only if Rune exposes it).
  - Hotkeys: every manifest command with a shortcut recorder (click → press keys → saved; Backspace clears = disabled
    ""; Escape cancels); conflicts (same accelerator twice, incl. main hotkey) shown inline and not saved.
  - Appearance: preview themes with synthetic data only. Moving focus never saves. Enter, Space or a click commits
    a choice. Match theme removes the icon override. Reset appearance clears both preferences in one edit.
  - Plugin pages generated from the plugin's settings schema. Quicklinks page: its schema fields plus a list of links
    with Add/Edit/Delete reusing the quicklinks plugin's form/actions (via its View) — or, if that's awkward in a
    second window, a button "Manage in Sigil" that opens the quicklinks command (writer's choice, report which).
  - Toggles/choices save immediately; text/number/list/folder fields save on Enter or blur; invalid values show an
    inline error and aren't written. A broken section shows its parse error at the top of the page with the fields
    at defaults; saving a valid field rewrites the section.
- Core: `sigil_core::settings` — `SettingsSchema { fields: Vec<SettingField> }`, `SettingField { key, label, help,
  kind, default }`, `FieldKind { Text, Number{min,max,integer}, Toggle, Choice(Vec<(value,label)>), Secret{account},
  List (strings), Folder, File, Hotkey }`, `SettingValue` (toml-compatible), and `validate(&schema, key, &value)`. `File`
  renders as a text field with a **Browse…** file picker. Each
  plugin crate exposes `pub fn settings_schema() -> SettingsSchema` matching its Settings struct exactly (a test per
  plugin deserializes a section built from all defaults and from changed values).
- Core: `sigil_core::config_file` — process-wide locked edit of config.toml with toml_edit: read → closure edits the
  document → keep CRLF/terminal-newline/comments (logic moved from quicklinks config.rs) → re-parse → write_atomic
  keeping permissions. Quicklinks and the shell both use it.
- Live reload: `Registry::replace(plugin: Arc<dyn Plugin>)` stops the old instance (new `Plugin::stop(&self)` default
  no-op: plugins with timers/workers stop them) and starts the new one, republishing its catalog and commands; the
  shell rebuilds the plugin from the saved section (same per-section parse path as startup) and reconciles hotkeys.
  Accepted: changing clipboard settings drops in-memory incognito entries.
- Secrets: OS keychain via the `keyring` crate (approved dep; macOS Keychain, Linux Secret Service), service
  "sigil", account "<plugin>.<field>". Resolution: keychain → config value → env (GIF: KLIPY_API_KEY). The shell
  injects resolved secrets into the plugin's settings at build time; secrets never written to config.toml, logs or
  HUDs; the field shows "Stored in Keychain" with Reveal/Replace/Remove (SSH passphrase
  exception below); masked in streamer mode. Keychain unavailable → inline error, fall back to
  config/env.
- SSH exception (Dev Tools, macOS only): Settings offers Set/Replace/Remove, with no Reveal, for
  a masked SSH passphrase. It lives only in Keychain account `devtools.ssh_passphrase`; no
  config or env value is used and nothing is written to TOML. Explicit Save verifies the
  passphrase against the encrypted key at `ssh_key_path`, preserves entered whitespace exactly
  (no trimming), and binds the stored passphrase to a digest of the exact encrypted key file's
  bytes. Manual decrypt prompts never save.
- Evidence: headless screenshots of the settings window pages (General, Hotkeys with a conflict, Clipboard, GIF with a
  stored key masked, a broken section) under /tmp/opencode/sigil-evidence/settings/.

- Empty/unset values: an empty Text/Secret/List value removes the key from the section (plugin default applies).
  Optional numbers use 0 = "no limit" (clipboard max_entries 0 ⇒ None).
- Incognito is plugin state toggled from Sigil, not a config field; the Clipboard page doesn't show it (scope
  cut, 2026-12-18).

### Settings review decisions (root)
- Clipboard: the latest requested incognito state survives plugin replacement (queued toggles aren't lost; only
  in-memory entries are dropped). Emoji: stop() flushes pending recent-picks saves before a replacement loads.
- Shell settings: section errors tracked structurally by section id from Config::parse (no string matching), incl.
  built-in sections (hotkeys, general); a malformed built-in section shows a banner and saving repairs it.
  Lists edited as one entry per row (add/remove), never comma-joined. Secrets trimmed; empty-after-trim rejected inline
  (Remove deletes); typed/revealed secrets held in Zeroizing<String>. Main hotkey can't be cleared (Backspace ignored
  on General). Hotkey changes: register the new shortcut first, unregister the old only on success; failure keeps the
  old binding, shows the error on the row and doesn't write config. Rune's parser is authoritative for accelerator
  syntax; core validate() for Hotkey only checks structure (string; "" allowed for commands). macOS displays ⌘⌥⌃⇧ glyphs.
  Settings pages reload from disk each time the window opens (and after a Changed error). Quicklinks with a broken
  section: banner with manual-repair guidance + "Reveal config.toml"; Manage disabled while the plugin is disabled.
  Keychain reads happen on a worker after startup (GIF starts with config/env key, then Registry::replace with the
  keychain key if different); keychain I/O happens outside the config lock.
- Core config_file::edit skips the write when the output equals the original; Changed error text is neutral
  ("config.toml changed on disk — try again").

- Accepted: while typing, a secret lives in Rune's TextEdit String buffer (masked; outside our control).

### Settings tear swarm fixes (root, 2026-12-18)
- Core validate: integer fields compare exactly (no f64 rounding) against their bounds.
- Core runtime: a retired instance's Host can't emit (like publish). Search jobs never call a retired plugin's
  suggest and never return a retired instance's catalog: queued jobs resolve the current instance at execution time
  (or drop retired contributions).
- Core settings: `FieldKind::Validated { check: fn(&str) -> Result<(), String> }` — a text field with a plugin-supplied
  check run by validate(); the shell renders it like Text. GIF locale uses it (same rule as deserialization).
- Shell: reloading settings from disk reconciles global shortcut registrations with the effective bindings on disk
  (register-first; failures reported, old kept). Resetting a list to its default rebuilds its rows.
- GIF: the disk cache budget is enforced when the plugin starts (incl. after replacement), on a worker.
- Quicklinks: stop() waits for in-flight config edits; start() re-reads its links from config_path when it has one, so a
  replacement never starts from a stale snapshot.

### Settings swarm review decisions (root, after e8852a0)
- Core runtime: retired contributions are removed before ranking/limit; retired instances never receive suggest()
  calls from queued jobs (asserted by invocation records); Registry drop marks instances retired; filtering by plugin
  id (no catalog copy); FieldKind::Validated equality compares the variant only (documented).
- Shell: Registry::replace (plugin stop/start) runs off the UI thread. The production settings-reload reconcile is one
  function used by both reload() and tests; no cfg(test) branches in product code. Tests never touch the real
  keychain (in-memory vault everywhere). Render-heavy properties have finite budgets and reduced default runs; child
  processes receive the exact test name.
- GIF: one disk lock per cache directory shared across instances (old downloads can't write after a replacement's
  cleanup); a cache entry vanishing between lookup and open is a miss (re-download), not an error.
- Test reliability: every tear property sets explicit per-trial and total budgets sized for a loaded machine; SQLite/
  disk-heavy properties use /dev/shm (fallback temp) and fewer default runs; deeper runs stay available via env.

- Replacement vs routing (root, after recheck): while a plugin is being replaced, the registry routes nothing to the
  retiring instance: perform/open return a HUD "Applying settings — try again" (no blocking), events (e.g.
  ClipboardChanged, PanelShown) are queued and delivered to the new instance after its start; hosts/views of the old
  instance are inert, and the shell pops views bound to a replaced plugin when replacement completes. Only started
  instances are routed to. Accepted: emoji reload_props imports the shared clipboard test helper via #[path]
  (workspace-only crates, never packaged).
- Routing recheck (root): executing an inactive frame's cached Run::Effect actions is allowed (effects are data and
  never reach the retiring instance). Reentrant lifecycle calls (start/replace from plugin callbacks) are impossible —
  plugins only hold a Host — so the lifecycle mutex stays as is. Opening a view returns its replacement generation
  from the same routing decision.
- Accepted: a view pushed by an action (perform → Push) still reads its generation separately; if a replacement
  finishes in that instant, the fresh view may be popped and the user reopens it (no data risk).

## Releases and updates (approved 2026-12-19)

Stable releases use the Cargo version. Dev builds set `SIGIL_VERSION` at build time
and publish after CI passes. `sign.sh` checks the signing key against the embedded
public key. `sigil --version` prints the version before starting Rune.

Checks start after ten seconds and repeat hourly on stable or every ten minutes on
dev. A feed 404 means no release yet. Failures retry after one minute, doubling to
an hour. In `[updates]`, `check = false` leaves manual checks available. Debug builds,
fixtures, headless scenes and `SIGIL_DISABLE_UPDATES=1` skip all checks.

On macOS, new script installs prefer a writable, free `/Applications/Sigil.app`, otherwise
`~/Applications/Sigil.app`. The installer never prompts for administrator privileges or knowingly
overwrites an unrelated app. A shared `/Applications` bundle is visible to all accounts, but the receipt
(`~/Library/Application Support/sigil/install.json`) is per-account. Sigil can update itself only when its
installation path matches its account's receipt. Self-updates stay at that recorded path. Rerunning
`install.sh` may migrate a validated, receipt-backed current-user `~/Applications/Sigil.app` to a
writable, free `/Applications/Sigil.app`, with no duplicate or overwrite. Settings are preserved, the
receipt is updated, and Launch at Login is restored if it was enabled. macOS may require approval again;
failure rolls back. Migration requires a release with the login helper. Older downloads install in place
instead. Other copies link to the release page. Sigil verifies size, SHA-256
and Ed25519 signature before staging each download in a unique cache directory. Failed checks
preserve the last offer. Restart installs and relaunches on a worker; normal quit
installs synchronously. macOS swaps bundles. Linux switches `current` and relies on
systemd to restart only when the service’s `MainPID` matches Sigil.

When updates are enabled and an update is staged, the shell pins “Restart to
Update Sigil (vX)” once above recent items in the root list for an empty or
whitespace-only query. The update is the default selection unless Calendar shows a meeting above it.
Typed queries remove the pin. That restart item carries `Attention::Important` (updates enabled and an update
staged); attention changes neither this pinning nor the default selection.

Streamer mode, updates and launch at login share one catalog slot. Disabling updates
leaves login controls available in desktop release builds.

### Release automation (approved 2026-12-19)

On each push to `main`, release-please opens or updates a PR such as
`chore(main): release 0.2.0`. It bumps `shell/Cargo.toml` and `Cargo.lock`
and prepends a `CHANGELOG.md` entry from Conventional Commits. Before 1.0,
`feat` bumps the minor version and `fix` bumps the patch. The changelog shows
Features, Bug Fixes, and Performance Improvements. It omits `chore`, `ci`,
`test`, `docs`, `refactor`, and `build`.

Merging the PR approves the release. The PR skips CI because release-please
uses `GITHUB_TOKEN`. Two jobs run release-please. Builds wait for the job
that creates draft releases and tags. The job that updates the release PR
cannot block builds or publication.

A push to `main` publishes stable if `v<Cargo version>` points to that push's
commit. Otherwise it publishes dev. A retry of a tagged commit stays on
stable. A push queued before the release merge stays on dev. The merge
publishes only stable, so dev installs get the next build on the following
push to `main`.

CI runs before signing. `build-macos` stays ad-hoc signed and secret-free.
The main-only `sign-macos` job in the `apple-signing` environment verifies
the `macos` artifact, re-signs the one app with a Developer ID Application
certificate for `APPLE_TEAM_ID`, notarizes and staples the app, validates the
final bytes, and uploads `macos-signed` with a fresh `SHA256SUMS`.
`sign-publish` consumes `macos-signed` and its digest, then Ed25519-signs
the final archive hash. Any Apple failure fails the run and publishes
nothing on either platform; there is no ad-hoc fallback. A rerun after
signing succeeds reuses `macos-signed`; a signing failure reruns signing.

For stable, publication fails unless exactly one GitHub release matches the
tag. The workflow uploads the signed archives, `SHA256SUMS`, and
`stable.json`, adds the macOS permissions reminder to the changelog entry
once, and publishes by release ID. It marks the release latest only if the
version exceeds the current latest stable. Older releases remain available
without changing the stable feed. Signing does not promise that macOS
preserves Accessibility, Calendar, or Keychain access, or Launch at Login
approval. Users grant Accessibility the first time they paste from Sigil,
and the ad-hoc to signed transition may prompt again for Accessibility,
Calendar, or Keychain access.

Manual runs offer `check` and `dev`. A check builds the archives, runs
`sign-macos`, Ed25519-signs the final archives, and saves the `signed`
artifact without publishing. A check never runs `publish.sh`, so it does not
prove the stable publication guard. Dev versions use the next
patch after the Cargo version (`<major>.<minor>.<patch+1>-dev.<run number>`)
to sort above stable. To retry a failed stable publish, select
**Re-run failed jobs** on the original run.

### Updates settings page (approved 2026-12-19)

Every build shows Updates after Hotkeys. The installed version appears
above Release channel and wraps within 300 px. Release channel (Stable or Dev) and
Check automatically apply live on save and when Settings reloads. Switching
channels drops the old offer, even if staged, clears the ETag and prevents an
in-flight check from publishing. Automatic checks resume on the new channel
after 10 s if enabled.

## Plugin enable switch (approved 2026-12-19)

The shell prepends an **Enabled** switch (`FieldKind::Toggle`) to each plugin's settings schema.
Apps and Processes have only this switch. The built-in `sigil` plugin stays enabled so Settings, Quit,
Check for Updates, streamer mode, and launch at login remain available.

In `config.toml`, `enabled = false` under `[plugins.<id>]` turns the plugin off.
Direct edits take effect at the next launch. A missing key enables every plugin except Calendar.
Calendar requires explicit `enabled = true`. Missing, invalid, or reset settings leave it off.
A non-boolean value is a section error. The shell reads and removes the key before the
plugin decodes the remaining fields, so plugin crates and their `Settings` structs stay unchanged.
`[plugins.apps]` and `[plugins.processes]` accept only `enabled`; `[plugins.calendar]` accepts
`enabled` and `reminder_seconds` (see Calendar quick join).
You can turn off a plugin even if its section has an error. The switch normally writes only
`enabled`. For Apps and Processes, it rewrites a broken section and drops unsupported keys.

At startup, the shell builds the `Disabled` placeholder with an empty manifest for each disabled
plugin. Turning the switch off calls `Registry::replace` to install the same placeholder immediately
and pops any open view of the plugin. Disabled plugins contribute no search results, commands,
or global hotkeys and run no background work. Turning off Clipboard also stops clipboard capture.
Saving settings reuses the shortcut
reconciliation logic to unregister shortcuts for commands that disappeared and register new ones.

The other settings stay visible and editable. Saved changes apply when the plugin starts again,
  except Dev Tools `ssh_key_path`, which Clipboard History uses while Dev Tools is disabled.
Sigil keeps clipboard history, the GIF cache, emoji recents, frecency, and `[hotkeys]` overrides.
**Hotkeys** hides the plugin's commands until you turn it back on, then shows their saved shortcuts.
When you edit shortcuts in **Settings**, conflict checks include disabled plugins' commands.
If you enter a conflict directly in `[hotkeys]`, Sigil reports a shortcut error when you turn
the plugin back on, just as it does at startup.

## Quicklinks management (approved 2026-12-19)

- Core: `Effect::Pop` returns to the previous view and keeps the panel open. The shell applies a Pop only while the
  view that was on top when its action ran is still on top, so Escape, another action, or hiding the panel drops it.
  Navigation doesn't change the action generation, so other worker effects still apply after Escape.
- Command "manage" titled "Manage Quicklinks" lists every link. A "Create Quicklink" row comes first when the query is
  empty or nothing matches. The links follow in two sections, "Saved in Sigil" (links.json, in ID order) and
  "config.toml" (file order), and an empty section is hidden. The query filters by a case-insensitive substring of the
  name, keyword, or URL. The list refreshes whenever the catalog changes.
- Each link in Manage has the root-search actions plus Duplicate (⌘D) and Create Quicklink (⌘N). Duplicate opens the
  Create form with "<name> copy", the same URL and icon, and no keyword.
- Saving from an editor opened in Manage ends with "Quicklink saved" and Pop. The "create" command and Edit from root
  search still close the panel.
- Delete, from root search or Manage, first pushes a confirm view with one button, `Delete “<name>”`. Confirming
  deletes the link, shows "Quicklink deleted", and pops back.
- Create and Edit have an optional Icon field that accepts one extended grapheme cluster, such as an emoji, checked
  with `unicode-segmentation`. Clearing it removes the icon, and config links gain or lose their `icon` key.
- Create and Duplicate have a "Save to" choice, Sigil (default) or config.toml, shown only when the plugin has the
  config path. Edit never moves a link between stores. A link saved to config.toml is appended in the file's style:
  an inline table in `links = [...]`, or a `[[plugins.quicklinks.links]]` table, which is also the form used when
  there is no `links` key. If the file's link count differs from the loaded catalog, nothing is written and the HUD
  says "config.toml changed — reopen Sigil".
- Settings → Quicklinks: "Manage in Sigil" opens Manage Quicklinks.

## GitHub plugin — approved 2026-12-19

- Crate `plugins/github` (`sigil-github`), plugin id `github`. **Search Repositories** (`github.repos`) and
  **Pull Requests** (`github.prs`) open lists. Both commands carry the keyword `github`, so typing `github`
  in root search lists both. `gh <terms>` and `gh pr <terms>` each suggest
  one action that opens the corresponding list with the terms filled in. Prefixes ignore case and require
  terms. Repositories and pull requests stay out of the root catalog.
- `[plugins.github]` accepts `enabled`, `token`, `orgs` (default `[]`) and `refresh_minutes` (5–1440, default 15).
  Deserialization trims organization names, drops blanks and removes duplicates case-insensitively,
  preserving first spelling and order. It accepts all other text. An unreadable organization fails the
  whole refresh with `OrgUnavailable`; the warning item offers **Retry** and **Open Settings**.
  Settings saves the token in the OS keychain as `github.token`. It takes precedence over `token` in
  config. The plugin ignores `GITHUB_TOKEN` and never runs `gh`.
  At startup the shell builds from config first. A worker replaces the enabled plugin if the keychain
  supplies a different token. The initial instance can start a refresh with the config token first.
- `GraphQl` implements `Provider` with `ureq`. It posts to `https://api.github.com/graphql` with the token
  only in the `Authorization` header (HTTPS only, no redirects, 10 s timeout, 8 MiB response limit).
  A refresh reads `viewer.login`, then pages through the viewer's repositories (owner, collaborator,
  organization member) and each configured organization's repositories. Each source returns up to 50
  cursor pages of 100, newest push first. `Sync` merges by `nameWithOwner` and sorts by last push,
  newest first. Private repositories and forks qualify. Archived repositories stay hidden.
- One request runs three aliased `search(type: ISSUE, first: 50)` queries for `is:pr is:open archived:false`.
  `review-requested:@me`, `author:@me` and `assignee:@me` populate **Review Requested**, **Created by Me**
  and **Assigned to Me**, in that order. Each repository and PR number pair appears only in its first group.
- With a token, a startup worker loads `data_dir()/recent.json` and `cache_dir()/catalog.json`, schedules
  the repeating timer and refreshes immediately. The version 1 snapshot holds the login, fetch time,
  repositories and PR groups. `Sync` ignores unreadable or incompatible snapshots. It writes the snapshot
  atomically after all requests succeed. Opening either view requests a refresh if the snapshot is missing
  or older than 60 s. Only one refresh runs per instance. `stop()` sets a flag and waits out catalog writes
  and deletions. Workers check the flag before requests, catalog changes on disk and timer rescheduling.
  Queued saves of recent opens can finish after replacement.
- HTTP 401 or an invalid authorization header gives `Unauthorized`. HTTP 429, GraphQL `RATE_LIMITED`
  and HTTP 403 with `Retry-After`, zero remaining quota or a secondary rate limit message give `RateLimited`.
  Other HTTP failures give `Http(code)`. Transport failures give `Network`. A null organization or an error
  path starting at `organization` gives `OrgUnavailable` and stops the refresh. For partial responses
  (including SSO restrictions), the decoder accepts usable data only if every remaining error is
  `FORBIDDEN`. It skips null nodes. Other GraphQL errors and malformed or oversized data give
  `Decode` (“Unexpected response from GitHub”).
- Without a token, the plugin leaves `catalog.json` untouched and makes no requests. **Add a GitHub token**
  opens Sigil settings. `Unauthorized` drops visible results and deletes `catalog.json`.
  If a refresh fails after authenticating a different login, the plugin does the same. Other failures keep the previous snapshot and prepend **Couldn't refresh:** with the
  error. Without a snapshot the view shows **Loading from GitHub…** or the error alone. **Retry**
  bypasses the age check.
- Both views filter locally with `nucleo-matcher`, hide empty sections and rebuild on query changes or
  when `poll()` sees new state. Enter opens the item in your browser. `cmd+shift+c` copies its URL.
- Repository rows show `owner/name`, description and **Private** and **Fork** tags as applicable.
  Enter moves the name to the front of **Recent** (50 names, atomic worker saves shared by file path).
  **Repositories** lists the rest in push order. A query ranks **Results** by `owner/name` match, then recency.
  Other actions copy `git clone https://github.com/owner/name.git` or open `/pulls`, `/issues` or `/actions`.
- PR rows show `#number title`, `owner/name · branch`, latest commit checks (`✓`, `✗`, `●`), review
  decision and draft status. Each group ranks matches by the best score across number, title, repository
  and branch. Other actions copy the branch or `gh pr checkout <number> -R owner/name`.
- Provider tests inject HTTP fixtures. A fake `Provider` and queued `Services` drive view and refresh tests.
  Property tests cover settings, paging, merging, cache handling and replacement. Shell tests use a fake
  `Vault` to check token precedence and separate GitHub and GIF accounts.

## AWS Environments plugin

- Crate `plugins/aws` (`sigil-aws`), plugin id `aws`. **AWS Environments** (`aws.environments`) lists
  assigned accounts and roles. **Sync AWS Environments** (`aws.sync`) opens the list and starts sign-in.
  A case-insensitive `aws <terms>` prefix suggests opening the list with the nonempty terms filled in.
- `[plugins.aws]` accepts `enabled`, `start_url`, `region` and `default_console_region`. Blank strings
  count as unset. Sync requires the HTTPS portal URL and IAM Identity Center region. The URL excludes
  credentials, query and fragment; trailing slashes are removed. Both regions follow the AWS naming
  pattern (e.g. `us-east-1`, `us-gov-west-1`), with a 32-character limit.
- On manual sync, `AwsSso` posts to `/client/register`, `/device_authorization` and `/token` on
  `oidc.{region}.amazonaws.com`. The browser handles approval while the list shows the user verification code.
  The worker polls for a token, then pages through `/assignment/accounts` and each account’s
  `/assignment/roles` on `portal.sso.{region}.amazonaws.com`. Both OIDC and Portal use
  `.amazonaws.com.cn` for `cn-*` regions and `.amazonaws.com` elsewhere, including `us-gov-*`.
  Client secrets, device codes and tokens
  live only in memory for that sync. Cancellation and plugin replacement invalidate pending work.
- Startup publishes the versioned `cache_dir()/catalog.json` to root search when the portal URL and
  region match. A successful sync atomically replaces the cache and publishes one item per distinct
  account and role. A repeated `next_token`, page-limit exhaustion or a cache-write failure fails
  the sync. Failed syncs preserve the previous catalog below a warning and suppress the success HUD.
- A single role shows as **account** with `role · account ID` below. Multiple roles show as
  **account (role)** with the account ID below. Open and Copy use
  `{start_url}/#/console?account_id={id}&role_name={role}` with percent-encoded values. Setting
  `default_console_region` appends an encoded `destination` for regional Console Home.
  Regional destinations use `console.amazonaws.cn` for `cn-*`, `console.amazonaws-us-gov.com`
  for `us-gov-*` and `console.aws.amazon.com` for commercial regions.
- Local HTTP fixtures exercise OIDC and Portal requests. Property tests cover settings, shortcut
  encoding and sync transitions with a fake provider. Offline snapshots drive launcher scenes.

### Performance guardrails (root, 2026-12-20)
- `Latest::request` skips executing closures whose generation is already superseded or dropped before starting.
- `Frecency::snapshot_shared` caches an `Arc<FrecencySnapshot>` per 60-second bucket (invalidated on `record()`, evaluated at the request's exact timestamp on cache miss) and `Registry::search_job_shared` accepts it directly.
- Linux app launch (`plugins/apps`) returns `Effect::Close` immediately after validating the desktop path, runs `gio`/`gtk-launch` and reaping on a worker, and emits `Effect::Hud` asynchronously if all helpers fail.
- Favicons share one HTTP agent, bound worker concurrency to 2 in-flight jobs and 32 pending origins (evicting oldest pending reservations on overflow), and release reservations via a `Drop` guard on spawn failure or panic.
- Heavy plugin list views (`plugins/clipboard`, `plugins/github`, `plugins/scripts`) filter and rank the full catalog first, then cap materialized rows at 200 shared across sections.
- Clipboard keeps saved `Entry` previews compact (320-byte text prefix, 4 KiB search text, exact `text_len` metadata) and loads full text/HTML from SQLite off the UI thread (copy/paste on worker, 8 KiB detail preview via `View::selected` + `Latest`, keeping `View::detail` pure). Incognito PNG bytes are bounded to 128 MiB with oldest-first image eviction.

## Calendar quick join (approved 2026-12-21)

The shell injects a read-only EventKit provider into Calendar. Only an explicit enable in
**Settings → Calendar** can prompt for access. macOS 13 requires calendar access and macOS 14+
requires full access to read events. For blocked access, Settings points to
**System Settings → Privacy & Security → Calendars**. Linux returns no meetings.

A serial worker checks access before reading all synced calendars at startup and on panel show.
While Calendar is enabled, it refreshes every 60 seconds even when the panel is hidden.
The shell updates the root list only when the panel is visible. The shell coalesces reads and
discards stale completions.
Denial, failure, disable, or stop clears the in-memory snapshot.

While Sigil is running, a reminder popup shows only while the launcher panel is hidden, by
default 60 seconds before a meeting starts. **Settings → Calendar** offers Off, At start, 30
seconds, 1, 2, 5, or 10 minutes, stored in `[plugins.calendar]` as `reminder_seconds = "off"` or
`"0"`, `"30"`, `"60"`, `"120"`, `"300"`, or `"600"` (missing means `"60"`). An invalid value or
unsupported key is a section error and fails closed: no rows or popup. The popup does not
steal focus. Its center lies one-third of the way down the full display under the pointer
when it opens, centered horizontally. It shows one meeting at a time and is joinable from
`start - reminder_seconds` until the earlier of the meeting's end and `start + 300`.
Opening the launcher hides it without
dismissing the occurrence; it returns on close if still due. One destination joins directly;
several are selectable in the popup. Dismiss suppresses only that occurrence.

The shell prepends meetings to the root display without changing `root_hits`, ranking, or result limits.
Ongoing meetings precede those starting within 30 minutes. A meeting with `0 < start - now <= 300` seconds
carries `Attention::TimeSensitive` on its row. Each occurrence gets one root row, even when
it has several destinations. Destination parsing and distinct-destination validation do not change.
The displayed query filters occurrences, not individual destinations. A case-insensitive substring match
on the title or on any provider keeps the occurrence and all of its options.
The first meeting is the initial selection. A late first read can select it only before user interaction.
Refresh preserves the root selection by the occurrence's opaque key where it survives and falls back to
the first row if it disappears. While the picker is open, refresh preserves the highlighted link by the
destination's opaque key where it survives. If the highlighted link or its occurrence disappears, the
shell dismisses the picker.

Enter on a root row with one destination opens that destination. Enter on a root row with several
destinations opens the existing Actions picker. Up/Down moves the highlight in the picker, and Enter
opens the highlighted destination. Escape dismisses the picker without clearing the query. It restores
the occurrence selection when that occurrence still exists. Picker labels number links from the same
provider within an occurrence. A provider with one link in an occurrence gets no number.
Streamer mode hides calendar rows, the picker, and the reminder popup.

Opening a destination rechecks the root view, streamer mode, active instance, access, opaque
destination key, and time. The shell opens the destination URL once and hides on success. Failure shows
only "Couldn't open meeting". Sigil never logs event data or records meeting usage. See the
[Calendar specification](../specs/calendar-quick-join.md) for link formats and occurrence identity.

## Native Blood application

Earlier sections govern plugin behavior, search/ranking, frecency, settings, themes,
clipboard capture, streamer mode, and update staging; this section adds the native-only
rules for the Blood app under `native/`.

- **Stock Blood, separate workspace.** Pin stock Blood 0.0.26 and prefer stock panel
  APIs (`set_panel_origin`, `panel_has_key_focus`, hotkey registration). Add a thin
  native binding only for a recorded stock gap (app discovery/open, macOS paste checks);
  no fork or other launcher's UI, with adaptations credited in `native/host/NOTICE`.
  Unsupported capabilities fail closed with the existing HUD/error text.
- **Platforms.** The first switch targets Apple Silicon Macs running macOS 15 or
  later. Keep platform-specific code behind host interfaces so Linux and Windows can
  follow. Linux x64 targets Debian 12; raising that floor needs separate approval.
  Linux is not required for the first switch. Calendar stays macOS-only. Linux is
  X11-native; Wayland shortcuts use the portal. A failed macOS registration leaves the
  panel hidden and is reported. On Linux, a failed grab or unavailable portal loses only
  the shortcut — manual launch stays available. Linux paste is copy-only.
- **Launcher ordering, intent, and focus.** Each edit or catalog refresh takes a fresh
  generation; stale or hidden replies drop. Edits defer actions, catalog refresh does
  not: pending Enter/shortcut intent is consumed once on the next current reply (no hit,
  no launch), selection is kept by `ItemRef`, and the displayed query is never rewritten.
  On macOS, each time the launcher opens, centre it horizontally in the usable area
  of the display under the pointer. Leave one third of the space left over after
  subtracting the launcher's height above the panel and two thirds below. If it does
  not fit on an axis, use the visible origin on that axis. Typing does not move the
  panel. Showing focuses the query without activating Sigil;
  Escape/blur hide without activation, and opening an app never forces focus back.
- **Wrapped editors.** Visual wraps add no `\n` and do not change logical line
  counts. Focus, edits, and copied selections refer to the original buffer. Plain
  multiline editors keep bounded in-memory undo/redo; masked rows wrap by bullet
  count and keep no undo history.
- **Highlighted-action footer.** While the actions menu is open, the footer names
  the highlighted action Enter will run, not the primary action.
- **Recording, privacy, and paste.** Earlier frecency gates hold: sensitive hits record
  nothing; streamer/suggested record global usage only. Clipboard incognito entries stay
  in memory only (see clipboard section). macOS paste rechecks destination and clipboard
  revision before Cmd+V, cancels on change, falls back to copy+HUD without Accessibility,
  and never reactivates the old process to force focus back. IDs, TOML/JSON/SQLite
  formats, Keychain accounts, privacy flags, and shortcuts stay compatible both ways.
- **Signed updates.** Downloaded bytes are verified — size, SHA-256, then Ed25519 under
  the fixed release key — before staging (see “Releases and updates”). A failed check or
  download preserves the last offer; starting a restart takes the staged offer, so a
  failed restart does not restore it and a fresh fetch is rescheduled instead. The manual
  Blood macOS 15 arm64 check (docs/releasing.md) runs hosted, uploads intermediate
  artifacts, and sends the bundle to Apple for notarization. Its final artifact is a
  signed candidate, not a published release: never publish it to stable/dev, mark it
  latest, or migrate a feed to it — macOS 13–14 Rune clients may install it and cannot run it.
- **Cutover, rollback, publication.** After macOS parity across all 11 plugins, get
  separate approval for a manual, single-owner switch. Quit Rune, back up any existing
  profile while stopped, then start Blood. Never run both at once. Rollback quits Blood
  and restarts the last Rune build. No publication, channel change, live-data change, or
  migration (automatic or via a transitional updater/legacy feed) without separate
  authorization.
