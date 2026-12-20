# Feature: Raycast-style inline script arguments

**Status:** Approved

**Decisions settled:** Round 1 (`pn-fe81e9`, approved)

## Change legend

| Mark | Meaning | Color |
| --- | --- | --- |
| `+` | added | green |
| `~` | changed | amber |
| `-` | removed | red |
| | unchanged | no fill |

## Problem statement

**Who:** Sigil users who run parameterized shell scripts with `@raycast.argument1..3` or `@sigil.argument1..3` metadata.

**What:** Selecting a parameterized script in Sigil's root search shows no argument inputs. Pressing `Enter` pushes a full `Screen::Form` view (`plugins/scripts/src/view.rs:11-68`) with vertically stacked fields, requiring an extra screen transition and submission step. In addition, `plugins/scripts/src/header.rs:28-40` ignores Raycast's legacy `"secure": true` flag, rendering those fields as unmasked plain text.

**Why it matters:** Raycast users rely on filling 1 to 3 short script arguments directly inside the root search bar (`Tab` to enter, `Enter` to run) without leaving root search. Keeping a separate full-screen form adds friction to quick commands and diverges from the Raycast script-command workflow that Sigil's header parser targets (`docs/design.md:215, 416-437`).

**Evidence:**
- `plugins/scripts/src/header.rs:28-40` already parses `argument1..3` (`text`, `password`, `dropdown`, `placeholder`, `optional`, `percentEncoded`, `data`), omitting only legacy `secure`.
- `plugins/scripts/src/view.rs:11-119` builds a `Screen::Form` (`Inputs`) for every script with arguments.
- `shell/src/view.rs:394-449` renders a single root search `text_input` with no inline argument controls.

## Proposed solution

Add a generic inline argument contract to `sigil-core` so any root-search `Item` can declare up to 3 ordered inline `Argument` descriptors (reusing `FieldKind`), and `Plugin::perform_with_args` receives the validated argument values alongside the action `Payload`. Keeping the descriptor generic in `sigil-core` means `shell` has no script-specific branching and `plugins/quicklinks` can adopt the same mechanism later without another protocol change.

Update `plugins/scripts` to normalize legacy `"secure": true` on text arguments to `Kind::Password` at the parse boundary (`header.rs`), attach inline `Argument` descriptors to each published script `Item` (`lib.rs`), and replace the multi-field `Inputs` form with a shared `prepare_args` validator/encoder plus a zero-field `Confirm` view when `needsConfirmation: true` (`view.rs`). Existing file-stamp and SHA-256 content revalidation (`docs/design.md:471-477, 591-607`) stays intact on both direct runs and confirmed runs.

Add an `inline_args` module in `shell` (`shell/src/inline_args.rs`) that owns the inline argument state machine, keyboard routing, anchored dropdown popup, validation borders, and secret lifecycle. When the selected root item declares `arguments`, `shell/src/view.rs` draws compact pills inside the 60 px search header beside the query input.
- `Tab` and `Shift+Tab` cycle through the query and argument pills.
- `Enter` submits the primary action when all required arguments are present. Otherwise, it marks empty required pills with `theme::ERROR_BORDER` and focuses the first one.
- `Up` and `Down` navigate root results unless a dropdown popup or action menu is open.
- `Escape` from a pill clears the values and returns focus to the query.

Password pills use Rune's secure mode (`set_secure(true)`), stay out of the accessibility tree and frecency history, and clear on selection change, panel hide, or submit.

### Settled design decisions (Round 1)

1. Render selected script arguments inline in the root search bar instead of pushing a multi-field `Screen::Form`.
2. Define inline arguments generically in `sigil-core`, migrate `plugins/scripts` now, and leave `plugins/quicklinks` unchanged in this PR.
3. Navigate with `Tab` / `Shift+Tab` (plus `Backspace` on an empty argument to step back, `Escape` to clear and return to query); `Enter` runs when required arguments are satisfied or highlights and focuses the first missing required argument; `Up` / `Down` keep navigating root results and reset inline inputs.
4. Render inline `dropdown` arguments as compact pills with an anchored choice popup on focus or click (`Up` / `Down` or click to pick, `Enter` / `Tab` to confirm, `Escape` to close), plus `Left` / `Right` cycling when closed.
5. Keep Raycast's 3-argument cap and positional argv passing (`$1..$3` with `percentEncoded`), and accept legacy `"secure": true` as `"type": "password"`.
6. When a script has both arguments and `needsConfirmation: true`, collect arguments inline and push the existing zero-field `"Run?"` confirmation screen on `Enter`, preserving revalidation.
7. Defer per-script aliases (`alias + space`) to a separate feature.
8. Mask inline `password` arguments in Rune secure mode, keep raw values out of the accessibility tree and frecency, and clear inline inputs on selection change, panel hide, or submit.

## Scope & deliverables

| Deliverable | Outcome | Effort | Owning paths | Depends on | Acceptance |
| --- | --- | --- | --- | --- | --- |
| D1 | Generic `Argument` descriptor on `Item`, `FieldKind: PartialEq + Eq`, `Plugin::perform_with_args`, and `Registry::perform_with_args` | S | `core/src/item.rs`, `core/src/plugin.rs`, `core/src/runtime.rs`, `core/tests/behavior.rs` | - | A1 |
| D2 | Legacy `"secure": true` normalization, `Item.arguments` publication, `perform_with_args` validation/encoding, and zero-field `Confirm` view in `sigil-scripts` | M | `plugins/scripts/src/header.rs`, `plugins/scripts/src/lib.rs`, `plugins/scripts/src/view.rs`, `plugins/scripts/src/props.rs`, `plugins/scripts/src/catalog_props.rs`, `plugins/scripts/src/exec_props.rs`, `plugins/scripts/src/tests.rs` | D1 | A2, A3, A4 |
| D3 | Shell inline argument state machine, keyboard and focus routing, search-bar pill layout, anchored dropdown popup, and secret clearing lifecycle | L | `shell/src/inline_args.rs`, `shell/src/shell.rs`, `shell/src/view.rs`, `shell/src/effects.rs`, `shell/src/navigation.rs`, `shell/src/main.rs` | D1 | A5, A6, A7, A8 |
| D4 | `tear-pbt` stateful properties and unit tests covering inline arg navigation, validation, dropdown popup, catalog refresh preservation, stale-search deferral, and password privacy | M | `shell/src/inline_args_props.rs`, `shell/src/main.rs`, `shell/src/tests.rs` | D2, D3 | A5, A6, A7, A8 |
| D5 | Headless script fixture scenes for default, error, dropdown-open, password-masked, and narrow-width screenshot captures | S | `shell/src/fixture.rs`, `shell/src/main.rs` | D2, D3 | A9 |
| D6 | Updated script and shell sections in `docs/design.md` matching inline arguments and legacy `secure` support | S | `docs/design.md` | D2, D3 | A10 |

## Non-goals

- Migrating `plugins/quicklinks` from its current keyword-tail and `Screen::Form` flow to inline search-bar arguments.
- Adding script aliases or `alias + space` auto-focus.
- Lifting Raycast's 3-argument cap (`argument1..argument3`), adding environment-variable injection, or adding dynamic placeholders (`{clipboard}`, `{date}`, `{uuid}`) to scripts.
- Changing `Screen::Form` dropdown controls (`‹` / `›` buttons in `shell/src/form.rs`).

## Types

### `sigil-core` contract changes (D1)

*Proposed change anchored to `core/src/item.rs:36-48, 196-235` and `core/src/plugin.rs:44-53`.*

```diff
diff --git a/core/src/item.rs b/core/src/item.rs
@@
+/// Inline input collected by the shell in root search before running an item's primary action.
+#[derive(Clone, Debug, PartialEq, Eq)]
+pub struct Argument {
+    pub placeholder: String,
+    pub optional: bool,
+    pub kind: FieldKind,
+}
+
 /// Searchable entry with at least one action.
 #[derive(Clone, Debug)]
 pub struct Item {
     pub key: ItemKey,
     pub title: String,
     pub subtitle: Option<String>,
     /// Safe stand-in title when masked, or None for ordinary items.
     pub sensitive: Option<String>,
     pub keywords: Vec<String>,
     pub icon: Icon,
     pub accessories: Vec<Accessory>,
+    /// Ordered inline inputs displayed in the root search bar when selected.
+    pub arguments: Vec<Argument>,
     pub actions: Actions,
 }
```

```diff
diff --git a/core/src/plugin.rs b/core/src/plugin.rs
@@
 /// Input control used to edit a field.
-#[derive(Clone, Debug)]
+#[derive(Clone, Debug, PartialEq, Eq)]
 pub enum FieldKind {
     /// Plain text input.
     Text,
     /// Secure input whose characters are masked on screen.
     Password,
     /// Ordered pairs of stored value and visible label.
     Dropdown(Vec<(String, String)>),
 }
```

| Field / Type | Before | After | Breaking | Affected |
| --- | --- | --- | --- | --- |
| `sigil_core::Argument` | absent | `{ placeholder: String, optional: bool, kind: FieldKind }` | no | `core`, `shell`, `plugins/scripts` |
| `sigil_core::Item.arguments` | absent | `Vec<Argument>` (initialized empty in `Item::new`) | no (`Item::new` used everywhere) | `core/src/item.rs`, `shell`, `plugins/scripts` |
| `sigil_core::FieldKind` | `Clone, Debug` | `Clone, Debug, PartialEq, Eq` | no | `core/src/plugin.rs`, `shell/src/inline_args.rs` |

### `plugins/scripts` header parsing (D2)

*Proposed change anchored to `plugins/scripts/src/header.rs:14-40, 102-120`.*

`header::Argument` stays unchanged downstream; an internal `RawArgument` deserializes legacy `"secure": true` and normalizes `Kind::Text` with `secure == true` into `Kind::Password` at parse time.

```diff
diff --git a/plugins/scripts/src/header.rs b/plugins/scripts/src/header.rs
@@
+#[derive(Deserialize)]
+#[serde(rename_all = "camelCase")]
+struct RawArgument {
+    #[serde(rename = "type")]
+    kind: Kind,
+    #[serde(default)]
+    placeholder: String,
+    #[serde(default)]
+    optional: bool,
+    #[serde(default)]
+    percent_encoded: bool,
+    #[serde(default)]
+    secure: bool,
+    #[serde(default)]
+    data: Vec<OptionData>,
+}
```

Normalization rule at parse time:
- `raw.secure && raw.kind == Kind::Text` maps to `Kind::Password`.
- `raw.secure && raw.kind == Kind::Password` remains `Kind::Password`.
- `raw.secure && raw.kind == Kind::Dropdown` remains `Kind::Dropdown` (dropdowns are validated for non-empty `data` as today).

### `shell` inline argument state machine (D3)

*Proposed new types owned by `shell/src/inline_args.rs` and held as `pub inline_args: Option<crate::inline_args::InlineArgs>` on `Shell` (`shell/src/shell.rs:70-104`).*

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    Query,
    Arg(usize),
}

pub(crate) enum ArgControl {
    Text(TextEdit),
    Password(TextEdit),
    Dropdown {
        /// Ordered `(value, label)` pairs from `FieldKind::Dropdown`.
        options: Vec<(String, String)>,
        /// `None` represents unset/empty for optional dropdowns.
        selected: Option<usize>,
        /// Read-only display input kept for uniform focus and placeholder rendering.
        edit: TextEdit,
    },
}

pub(crate) struct ArgField {
    pub spec: Argument,
    pub control: ArgControl,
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
```

And in `shell/src/shell.rs:21-29`:

```diff
diff --git a/shell/src/shell.rs b/shell/src/shell.rs
@@
 enum SearchState {
     Current,
     Edited,
     Submit,
+    FocusArgs,
     Shortcut(ShortcutKey),
 }
```

### Focus and popup state machine (proposed)

*Drawn from `shell/src/shell.rs`, `shell/src/view.rs`, and `shell/src/inline_args.rs` (spec).*

```mermaid
stateDiagram-v2
  [*] --> Query
  Query --> ArgFocused: Tab / Enter with missing required (+)
  ArgFocused --> ArgFocused: Tab or Shift+Tab between args (+)
  ArgFocused --> Query: Shift+Tab on arg 0 / Tab on last arg / Backspace on empty arg 0 / Escape / Up or Down (+)
  ArgFocused --> DropdownOpen: focus dropdown / click pill / Space on dropdown (+)
  DropdownOpen --> ArgFocused: Escape / Enter picks / click option (+)
  DropdownOpen --> Query: Tab from last arg / Shift+Tab from arg 0 / Cmd+K (+)
  ArgFocused --> Query: Submit valid args (clears values) (+)
```

Impossible states prevented by construction:
- `Password` cannot exist without `edit.is_secure() == true` (set unconditionally in `ArgControl::from_spec`).
- `DropdownPopup` cannot open on a non-dropdown argument or out-of-range index (validated on every transition and cleared whenever focus leaves `popup.arg`).
- Inline arguments cannot remain active when a view is pushed (`stack` non-empty) or after `Shell::reset` (panel hide/dismiss).

## Interfaces

### `sigil-core` plugin and registry dispatch (D1)

*Proposed change anchored to `core/src/item.rs:196-235`, `core/src/plugin.rs:183-189`, and `core/src/runtime.rs:589-594`.*

```diff
diff --git a/core/src/item.rs b/core/src/item.rs
@@
     pub fn accessory(mut self, a: Accessory) -> Self {
         self.accessories.push(a);
         self
     }
+    pub fn arguments(mut self, args: Vec<Argument>) -> Self {
+        self.arguments = args;
+        self
+    }
```

```diff
diff --git a/core/src/plugin.rs b/core/src/plugin.rs
@@
     /// Handle an owned action payload on the UI thread. Spawn blocking work through the host.
     fn perform(&self, _p: Payload, _host: &Host) -> Outcome {
         Outcome::Done(Vec::new())
     }
+    /// Handle an owned action payload with inline argument values collected by the shell.
+    /// Plugins without inline arguments inherit the default delegation to [`Self::perform`].
+    fn perform_with_args(&self, p: Payload, _args: Vec<String>, host: &Host) -> Outcome {
+        self.perform(p, host)
+    }
```

```diff
diff --git a/core/src/runtime.rs b/core/src/runtime.rs
@@
     /// Route the payload to a started plugin, or return a retry HUD during replacement.
     pub fn perform(&self, item: &ItemRef, p: Payload) -> Outcome {
         self.action(item.plugin, |plugin, host| plugin.perform(p, host))
             .outcome
     }
+    /// Route the payload and inline argument values to a started plugin, or return a retry HUD during replacement.
+    pub fn perform_with_args(&self, item: &ItemRef, p: Payload, args: Vec<String>) -> Outcome {
+        self.action(item.plugin, |plugin, host| {
+            plugin.perform_with_args(p, args, host)
+        })
+        .outcome
+    }
```

### `plugins/scripts` execution boundary (D2)

*Proposed change anchored to `plugins/scripts/src/lib.rs:535-562` and `plugins/scripts/src/view.rs:5-120`.*

```diff
diff --git a/plugins/scripts/src/lib.rs b/plugins/scripts/src/lib.rs
@@
     fn perform(&self, p: Payload, host: &Host) -> Outcome {
+        self.perform_with_args(p, Vec::new(), host)
+    }
+    fn perform_with_args(&self, p: Payload, args: Vec<String>, host: &Host) -> Outcome {
         let Some((revision, path)) = p.0.split_once(':') else {
             return Outcome::Done(vec![Effect::Hud(CHANGED.into())]);
         };
         ...
         match script {
-            Some(script) => view::open(script, manual, host),
+            Some(script) => view::run_with_args(script, manual, args, host),
             None => {
                 self.state.lock().unwrap().publish(host);
                 Outcome::Done(vec![Effect::Hud(CHANGED.into())])
             }
         }
     }
```

In `plugins/scripts/src/view.rs`:
- `pub fn run_with_args(script: Arc<Script>, manual: Manual, raw_args: Vec<String>, host: &Host) -> Outcome`:
  1. Checks `manual.header_current(&script, host)`; on drift returns `Outcome::Done(vec![Effect::Hud(CHANGED.into())])`.
  2. Runs pure `prepare_args(&script.header.args, raw_args) -> Result<Vec<String>, &'static str>`:
     - Rejects count mismatch (`raw_args.len() != specs.len()`).
     - Rejects empty string when `!spec.optional`.
     - For `Kind::Dropdown`, allows empty string only when `spec.optional`; otherwise requires value membership in `spec.data`.
     - Applies `encode(&value)` when `spec.percent_encoded`.
  3. On validation error returns `Outcome::Done(vec![Effect::Hud("Invalid script arguments".into())])` (never spawns with malformed args).
  4. If `script.header.confirm`, pushes `Confirm { script, manual, args: encoded }`, which renders `Screen::Form(Form { fields: vec![], submit_title: "Run".into() })` and on `submit()` revalidates `header_current` before calling `launch`.
  5. Otherwise calls `launch(script, manual, encoded, host)` directly.

### End-to-end execution flow (proposed)

*Drawn from `shell/src/shell.rs`, `shell/src/effects.rs`, `shell/src/inline_args.rs`, `core/src/runtime.rs`, and `plugins/scripts/src/view.rs`.*

```mermaid
flowchart LR
  U[User types query and Tab/Enter] --> S[shell::inline_args validate +]
  S -- "missing required" --> E[highlight ERROR_BORDER + focus first missing +]
  S -- "valid Vec&lt;String&gt;" --> X[shell::effects::execute ~]
  X -- "clear InlineArgs +" --> R[Registry::perform_with_args +]
  R --> P[Scripts::perform_with_args +]
  P --> V[scripts::view::run_with_args ~]
  V -- "needsConfirmation = true" --> C[Push Confirm Form ~]
  V -- "needsConfirmation = false" --> L[launch worker + SHA-256 check]
  C -- "Enter" --> L
  classDef added fill:#d4f8d4,stroke:#2a2
  classDef changed fill:#fff3c4,stroke:#c90
  class S,E,R,P added
  class X,V,C changed
```

### `shell` integration points (D3)

- **`shell/src/inline_args.rs`** (new):
  - `Shell::sync_inline_args(&mut self, tx: Option<&mut Tx>)`: called after root search `collect()` and after `Up` / `Down` root selection changes.
    - If `!self.stack.is_empty()` or selected root item has `arguments.is_empty()`: clears `self.inline_args` (returning focus to `"query"` if an inline arg was focused).
    - If `self.inline_args` already matches the selected `ItemRef` and exact `arguments` slice (`==`): preserves current values and focus (so background catalog refreshes do not discard in-progress typing).
    - Otherwise: builds a fresh `InlineArgs` with `focus = Focus::Query` (and if an argument was previously focused, focuses `"query"` via `tx`).
  - `Shell::focus_inline_arg(&mut self, index: usize, tx: &mut Tx)`: moves focus to `Focus::Arg(index)`, sets `edit.focused` flags exclusively (clearing `self.input.focused`), requests native focus on `format!("inline-arg-{index}")`, and opens `DropdownPopup` if field `index` is a dropdown.
  - `Shell::focus_root_query(&mut self, clear_args: bool, tx: &mut Tx)`: returns focus to `Focus::Query`, closes any dropdown popup, optionally resets all inline arg values/errors, sets `self.input.focused = true`, and focuses `"query"`.
  - `Shell::inline_arg_key(&mut self, index: usize, ev: &KeyEvent, tx: &mut Tx) -> bool`: handles `Tab`, `Shift+Tab`, `Enter`, `Escape`, `Backspace`, `Up`, `Down`, `Left`, `Right`, `Space`, and shortcuts (`Cmd+K`, action shortcuts) for inline argument pills and open dropdown popups.
  - `Shell::try_take_inline_args(&mut self, tx: &mut Tx) -> Option<Vec<String>>`: validates all inline args for the selected root item. If any required argument is missing, marks all missing required fields with `error = true`, focuses the first missing field, and returns `None`. If valid, extracts values, resets inline arg state (clearing passwords and text), returns focus to `Query`, and returns `Some(values)`.
  - `render_pills(s: &Shell) -> Option<El>` and `render_dropdown_popup(s: &Shell) -> Option<El>`: renders 1 to 3 compact `34 px` pills inside `query_header` and the anchored popover directly below the active dropdown pill using `theme::POPOVER`, `theme::POPOVER_SELECTION`, `theme::FIELD`, `theme::FIELD_BORDER`, `theme::ACCENT`, and `theme::ERROR_BORDER`.
- **`shell/src/effects.rs`**:
  - In `Shell::execute(index, tx)`: when `self.stack.is_empty()` and `index == 0` (primary action) and the selected item has non-empty `arguments`, call `self.try_take_inline_args(tx)`. If `None`, stop without recording frecency or running the action. If `Some(args)`, dispatch `self.registry.perform_with_args(&item, payload, args)` instead of `perform`. Secondary actions (`index > 0`, e.g., `Show Script in Finder`, `Copy Path`) skip inline argument validation and execute directly.
- **`shell/src/view.rs`**:
  - Root `key()` handles `Tab` (when `s.stack.is_empty()` and `s.list.action.is_none()`): if `SearchState::Current` and selected item has inline args, focus arg 0; if search is in-flight, set `SearchState::FocusArgs`.
  - `query_header(s)` renders `render_pills(s)` beside the query input in root search. The query has a 72 px minimum width. Pills are 140 px wide for 1–2 arguments and 112 px wide for 3.
  - `panel(s, cx)` mounts `render_dropdown_popup(s)` above the results list (dismissed if action menu opens) and adds a `Tab   Arguments` (or `Tab   Next`) hint in the root footer when the selected item has inline arguments.
- **`shell/src/shell.rs`**:
  - `Shell::reset()` sets `self.inline_args = None`.
  - `Shell::poll()` handles `SearchState::FocusArgs` when `collect()` finishes (focusing arg 0 if the top hit has inline args).
  - `Shell::submit()` closes any open dropdown popup only via `inline_arg_key` or submits via `execute(0, tx)`.
- **`shell/src/navigation.rs`**:
  - `Shell::push_frame()` clears `self.inline_args = None` when pushing a view so inline values never persist underneath a stacked view.

## Project layout

```text
core/
├── src/
│   ├── item.rs                    # modify — add Argument struct, Item.arguments, Item::arguments builder
│   ├── plugin.rs                  # modify — derive PartialEq/Eq on FieldKind, add Plugin::perform_with_args
│   └── runtime.rs                 # modify — add Registry::perform_with_args
└── tests/
    └── behavior.rs                # modify — cover Item::arguments and default perform_with_args delegation
plugins/scripts/
└── src/
    ├── header.rs                  # modify — parse legacy "secure": true and normalize Text -> Password
    ├── lib.rs                     # modify — attach Item.arguments in Script::item, impl perform_with_args
    ├── view.rs                    # modify — replace multi-field Inputs with prepare_args + zero-field Confirm
    ├── props.rs                   # modify — add tear-pbt properties for legacy secure normalization
    ├── catalog_props.rs           # modify — update form assertions to inline Item.arguments + perform_with_args
    ├── exec_props.rs              # modify — cover run_with_args validation, percent-encoding, and Confirm revalidation
    └── tests.rs                   # modify — update script argument unit tests to the new contract
shell/
└── src/
    ├── inline_args.rs             # new — InlineArgs state machine, keyboard routing, pill & dropdown UI
    ├── inline_args_props.rs       # new — tear-pbt stateful properties for inline args & dropdown popup
    ├── shell.rs                   # modify — hold inline_args, SearchState::FocusArgs, reset & collect hooks
    ├── view.rs                    # modify — wire Tab, search-bar pills, dropdown popup, and footer hint
    ├── effects.rs                 # modify — validate/take inline args on primary action and call perform_with_args
    ├── navigation.rs              # modify — clear inline_args on push_frame
    ├── fixture.rs                 # modify — add script fixture scenes for screenshots
    ├── main.rs                    # modify — declare inline_args modules and register script screenshot scenes
    └── tests.rs                   # modify — add concrete headless UI tests for inline arguments
docs/
└── design.md                      # modify — document inline arguments on core/shell/scripts and legacy secure
```

## Acceptance criteria

- [ ] **A1 (`sigil-core` contract):** `Item::arguments` attaches ordered `Argument` descriptors using `FieldKind`; `Registry::perform_with_args` forwards values to `Plugin::perform_with_args`, and plugins that do not override `perform_with_args` automatically fall back to `Plugin::perform`.
- [ ] **A2 (Legacy `secure` parsing):** `@raycast.argumentN` and `@sigil.argumentN` with `"type": "text", "secure": true` parse as `Kind::Password` and publish `FieldKind::Password` on `Item.arguments`; `@sigil.*` still overrides `@raycast.*`.
- [ ] **A3 (Validation and encoding):** `Scripts::perform_with_args` rejects missing required arguments, invalid dropdown values, or mismatched counts without spawning the script; applies `percentEncoded` per argument; and passes positional argv `$1..$3` to the script process.
- [ ] **A4 (Confirmation and revalidation):** A script with both arguments and `needsConfirmation: true` pushes the zero-field `"Run?"` confirmation view on `perform_with_args` and revalidates file stamp, header, and SHA-256 content fingerprint before spawning; file drift returns the `"Script changed — run it again"` HUD and does not spawn.
- [ ] **A5 (Inline search-bar UX & keyboard flow):**
  - Selecting a script with 1 to 3 arguments shows inline pills in the root search header.
  - `Tab` and `Shift+Tab` cycle through the query and pills. `Backspace` on an empty pill steps back.
  - `Escape` from a pill clears values and returns focus to the query.
  - `Enter` marks empty required pills with `ERROR_BORDER` and focuses the first one without running the script.
  - With valid arguments, `Enter` runs the script or opens the required confirmation.
  - `Up` and `Down` navigate root results and reset inline inputs when the selection changes.
  - Secondary actions via `Cmd+Enter`, `Cmd+Shift+C` or the `Cmd+K` menu run without arguments.
- [ ] **A6 (Anchored dropdown popup & cycling):** Focusing or clicking a dropdown pill opens an anchored choice popup (`Up` / `Down` or click to pick, `Enter` confirms and closes, `Tab` confirms and advances, `Escape` closes without changing selection); when closed, `Left` / `Right` cycles choices (including `"None"` for optional dropdowns).
- [ ] **A7 (Concurrency & catalog refresh safety):** Fast typing followed by `Tab` while a root search is in-flight defers focusing inline arguments until the new search completes (`SearchState::FocusArgs`). A background catalog refresh that preserves the selected `ItemRef` and identical `arguments` preserves in-progress inline edits; if the item or its arguments change, inline state resets cleanly.
- [ ] **A8 (Password masking & secret clearing):** Inline `Password` pills set `TextEdit::set_secure(true)`, never expose raw characters in `accessibility_json()`, never write argument values to frecency, and clear all inline argument values on selection change, panel hide, push, or submission.
- [ ] **A9 (Visual verification):** Headless fixture scenes render cleanly (default 1–3 args, error highlight, open dropdown popup, password masked, and narrow viewport) with no text clipping, overlap, or private data in captured PNGs.
- [ ] **A10 (Design contract sync):** `docs/design.md` accurately describes inline search-bar arguments, `Item.arguments`, `Plugin::perform_with_args`, legacy `"secure": true`, and `needsConfirmation` interaction.

## Validation plan

| Acceptance | Check | Expected result | How to run | Prerequisites |
| --- | --- | --- | --- | --- |
| A1 | Unit tests for `Item::arguments` and `Registry::perform_with_args` default fallback | All assertions pass | `env -u RUSTUP_TOOLCHAIN cargo test -p sigil-core` | None |
| A2, A3, A4 | `tear-pbt` properties (`props.rs`, `catalog_props.rs`, `exec_props.rs`) and unit tests in `sigil-scripts`, plus planted-bug counterexample and `PBT_PROFILE=nightly` run | Replay reproduces the shrunk failure in the modified scratch copy; the unmodified property passes. | `env -u RUSTUP_TOOLCHAIN cargo test -p sigil-scripts` and `PBT_PROFILE=nightly env -u RUSTUP_TOOLCHAIN cargo test -p sigil-scripts` | Scratch copy in `/tmp/opencode/` for planted-bug proof |
| A5, A6, A7, A8 | `tear-pbt` stateful property (`inline_args_props.rs`) and headless Rune UI tests (`shell/src/tests.rs`), plus planted-bug proof and `PBT_PROFILE=nightly` run | Focus exclusivity, dropdown popup invariants, error borders, stale-search deferral, catalog refresh preservation, and a11y password privacy all hold | `env -u RUSTUP_TOOLCHAIN cargo test -p sigil inline_args` and `PBT_PROFILE=nightly env -u RUSTUP_TOOLCHAIN cargo test -p sigil inline_args` | Scratch copy in `/tmp/opencode/` for planted-bug proof |
| A9 | Headless scene screenshots at default (`720x560`) and narrow (`540x560`) sizes, visually inspected | Clean pill alignment, readable truncation, visible error border, anchored dropdown popup, masked password dots, zero private data | `env -u RUSTUP_TOOLCHAIN cargo build -p sigil && ./target/debug/sigil --scene <NAME> --snap /tmp/opencode/shots/<FILE>.png` | Headless build in PR worktree (and base worktree for modified existing scenes) |
| A1–A10 | Full workspace format, clippy, and test suite | Zero warnings, zero failures, docs accurate | `env -u RUSTUP_TOOLCHAIN cargo fmt --all --check && env -u RUSTUP_TOOLCHAIN cargo clippy --workspace --all-targets -- -D warnings && env -u RUSTUP_TOOLCHAIN cargo test --workspace` | None |

## Risks & mitigations

| Risk | Likelihood | Impact | Mitigation |
| --- | --- | --- | --- |
| Fast typing + `Tab` focuses or submits arguments for the previous search's top item | Medium | High | Add `SearchState::FocusArgs` alongside `SearchState::Submit` so `Tab` defers until `Latest` delivers fresh results; test in `inline_args_props.rs`. |
| Background catalog refresh (e.g., inline script timer) wipes in-progress inline argument input | Medium | Medium | Compare `ItemRef` and `Vec<Argument>` equality in `sync_inline_args`; preserve editing state when unchanged and reset when item or schema drifts; test in `inline_args_props.rs`. |
| Inline password values leak via accessibility tree or persist after navigating away | Low | High | Construct `ArgControl::Password` with `set_secure(true)` unconditionally, assert absence of raw secrets in `accessibility_json()`, and clear `InlineArgs` on selection change, push, reset, and submit. |
| Three argument pills crowd or clip the search bar on narrow layouts | Medium | Medium | Keep the query at least 72 px wide. Use 140 px pills for 1–2 arguments and 112 px pills for 3. Verify with both `720x560` and narrow `--size 540x560` scene screenshots. |

## Trade-offs made

| Chose | Over | Because |
| --- | --- | --- |
| Generic `Item.arguments` + `Plugin::perform_with_args` in `sigil-core` | Script-specific handling in `shell` | Keeps `shell` plugin-agnostic and lets `plugins/quicklinks` reuse inline arguments later without another core change. |
| Removing multi-field `Inputs` form in `plugins/scripts` in favor of inline args + zero-field `Confirm` | Maintaining both inline search-bar entry and a fallback multi-field `Inputs` form | Eliminates duplicate UI paths and validation logic while keeping `needsConfirmation` explicit. |
| `FieldKind::Dropdown(options)` holding only real options with `Argument.optional` driving `"None"` | Baking a synthetic `("", "None")` row into `FieldKind::Dropdown` | Keeps `Argument` data pure so `shell` can show the placeholder when unselected and render `"None"` consistently in the popup. |
| Anchored popover menu for inline dropdowns + `Left` / `Right` when closed | Reusing `form.rs`'s inline `‹` / `›` buttons with no popup | Narrow search-bar pills truncate option labels; a popover lets users see all choices at once while keeping keyboard cycling fast. |

## Open questions

None. All eight design decisions were approved in Round 1 (`pn-fe81e9`).

## Success metrics

- Parameterized scripts (`@raycast.argument1..3` / `@sigil.argument1..3`) run from root search in one search-bar flow (`Tab` → type → `Enter`) with zero pushed form screens when `needsConfirmation` is false.
- Legacy `"secure": true` scripts mask input identically to `"type": "password"`.
- All workspace checks (`fmt`, `clippy -D warnings`, `cargo test --workspace`) and nightly `tear-pbt` runs pass with green CI.
