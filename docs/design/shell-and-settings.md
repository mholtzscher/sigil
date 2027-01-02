# Shell, Settings, themes, and icons

Back to [Docs](../README.md).

## Shell behaviour

### Paths and config
- **Config**: `~/.config/sigil/config.toml` on macOS. Main hotkey defaults to `alt+space`. A missing file uses defaults. Each section parses independently: an error in one section does not reset others and is reported as an error item. Unknown `[plugins.<id>]` sections are errors.
- **Data and cache**: `~/Library/Application Support/sigil` and `~/Library/Caches/sigil` on macOS. Each plugin receives a subdirectory named by its ID, created on demand.

### Window, focus, and menu bar
- **Accessory panel**: Windowless accessory on macOS (menu-bar icon, no Dock icon). The global shortcut toggles it near the top centre of the display under the pointer (centred horizontally in usable area, 1/3 vertical space above and 2/3 below; clamped to visible origin if it doesn't fit). Typing never moves the panel.
- **Hotkey registration failure**: On macOS, leaves the panel hidden and reports the failure.
- **Focus**: Showing focuses the search field without activating Sigil. Escape and blur hide without activating Sigil; opening an app never forces focus back.
- **Escape & Backspace**: Escape closes an open action panel first, then pops a view, then hides. Backspace on an empty view query pops the view. Hiding resets the view stack to root unless opened from a command hotkey.
- **Menu bar (macOS)**: *Show Sigil* (with current main shortcut when available), *Settings*, when Letterbox is enabled a *Letterbox* section (*Start/Stop Sharing*, *Show/Hide Frame*, a *Frame Size* presets submenu, and an *Output* submenu for *Mirror window* / *Virtual display* / *Copy DeskPad display settings*), *Show in Finder* (the bundle the running process came from), and *Quit Sigil*. Closing Settings hides it while Sigil keeps running. Manual Finder/Spotlight open starts Sigil; launch-at-login and update relaunches start quietly.

### Navigation, views, and detail pane
- **Root search**: Preserves selection by `ItemRef` across refreshes. Up/Down move selection; Enter runs the primary action; `Cmd+K` toggles the action list; each action's own shortcut triggers it while open. While the action menu is open, the footer names the highlighted action rather than the primary action.
- **Attention**: Display-only — gold (`Important`), blue (`TimeSensitive`), red (`Critical`). Badges stay still on opaque window colour. Row backgrounds sweep on one synced 2-second cycle at theme peak alpha: **6%** default, **3.5%** Classic, **2%** Blood. Reduced motion shows a static tint with no sweep.
- **View stack**: Views sit above root search, each owning its query, placeholder, and selection by item key. Root and views share one selection, navigation, and action-execution path. View actions needing their plugin run in that plugin, not the root registry. Frecency records root hits only.
- **Detail pane**: Shown when the selected item returns one (wrapped text, optional image, metadata rows). JSON text gets syntax highlighting and line wrapping without altering copied/pasted text. Masked previews are always plain text.
- **Multiline input chip**: Collapses into an inline chip in the fixed 60 px command bar showing line count, size, and source (clipboard or pasted). Typing replaces the chip with single-line text; Backspace, Delete, or close clears it. `Cmd+C` copies and `Cmd+X` cuts an unmasked buffer. `Cmd+E` opens a scrollable monospace editor in the detail pane while results update live (Enter inserts newline; Escape, `Cmd+E`, or `Cmd+Enter` returns to results).
- **Inline arguments**: Rendered as pills beside the query. Tab / Shift+Tab cycle focus through query and pills; Backspace on an empty pill steps back; Escape clears values and focuses the query; Enter on an empty required pill marks it and focuses the first missing one. Secondary actions skip argument validation. Catalog refreshes preserve values/focus only for the same item with equal argument descriptors. Password arguments are masked and excluded from accessibility text.

### Async execution, effects, and paste
- **Search and suggestions**: Run off the UI thread. Each query edit or catalog refresh increments a generation; stale or hidden replies drop. Edits defer a pending Enter/shortcut intent to the next current reply; catalog refreshes do not. Replies never rewrite the displayed query.
- **Effect dismissal**: Decided once over an action's full effect list; strongest dismissal wins:
  - Hide immediately: `Open`, `OpenUrl`, `Reveal`, `Paste`, `Close`
  - Hide after HUD: `Copy`
  - Stay open: `Hud`, `OpenCommand`
  - Last HUD message wins; replacing a HUD keeps the strongest pending dismissal.
  - Action generation tracking: user hide/show invalidates pending non-HUD worker effects, while an action-caused hide does not.
- **Worker effects & toasts**: Run on the UI thread under the same dismissal policy. A HUD while hidden shows in a small non-activating toast for ~1.5 s and disappears when the panel shows (dropped if the platform has no overlay).
- **Paste (macOS)**: Writes clipboard, hides panel, rechecks destination app and clipboard revision, and only then posts `Cmd+V`. Any change cancels the paste. Never falls back to global paste and never reactivates the previous process. Without Accessibility permission, copies and shows a HUD.
- **Headless scenes**: Synthetic fixtures only — fixed fake items; never scan the real machine, read real clipboard history, or expose real credentials, app lists, paths, or usernames.

## Settings, themes, and icons

### Settings window and plugin pages
- **Pages**: Separate Settings window (`Cmd+,` from panel; closing hides it) with General, Hotkeys, Updates, Appearance, and one page per configurable plugin (including Apps, Processes, Dev Tools).
- **General & Hotkeys**:
  - General holds the main hotkey recorder, streamer toggle, and launch at login (where supported).
  - Hotkeys lists every command shortcut: click and press keys to save; Backspace clears a command binding (main hotkey cannot be cleared); Escape cancels. Conflicts (including with the main hotkey or a disabled plugin's command) show inline and do not save. Registration runs before writing config; a failed registration keeps the old binding and writes nothing.
- **Schema-driven plugin pages**: Field types are `text`, `number`, `toggle`, `choice`, `secret`, `list`, `folder`, `file`, `hotkey`, and `validated-text`.
  - Toggles and choices save immediately; text, number, list, folder, and file fields save on Enter or blur. Invalid values show an inline error and are not written.
  - A broken config section shows its parse error at the top of its page with fields at defaults; saving a valid field rewrites that section.
  - Empty text, secret, and list values remove the key. `0` for optional numeric limits means no limit. Lists edit one row per entry.
- **Enabled switches and instance replacement**:
  - Every plugin page starts with an Enabled switch (built-in `sigil` stays enabled). `enabled = false` immediately installs an empty placeholder, closes open views, and stops results, commands, hotkeys, and background work (and clipboard capture for Clipboard History). Direct file edits apply on next launch.
  - Missing `enabled` defaults to enabled for every plugin **except Calendar**, which requires explicit `enabled = true`.
  - Other settings stay editable while a plugin is off and apply when re-enabled. Exception: Clipboard History uses Dev Tools `ssh_key_paths` (and legacy `ssh_key_path`) even when Dev Tools is off.
  - Changing a plugin setting replaces the plugin instance: old timers/workers stop, the new instance republishes catalog/commands, and hotkeys reconcile. Clipboard settings changes drop in-memory incognito entries while preserving the latest requested incognito state. Emoji flushes pending recents before replacement loads.

### Secrets and Keychain
- **Resolution order**: Keychain → config value → environment (`KLIPY_API_KEY` is the only env fallback). Secrets never go to `config.toml`, logs, or HUDs.
- **Keychain service**: `sigil`, value cap **1 MiB**. Missing value and unavailable Keychain are distinct results.

| Keychain account | Owner | Env fallback | Settings actions |
| --- | --- | --- | --- |
| `github.token` | GitHub | None (ignores `GITHUB_TOKEN`) | Reveal, Replace, Remove |
| `gif.api_key` | GIF Search | `KLIPY_API_KEY` | Reveal, Replace, Remove |
| `devtools.ssh_passphrase` | Dev Tools / Messages (macOS only) | None | Set, Replace, Remove (no Reveal) |

- Secret fields display "Stored in Keychain", are masked in streamer mode, and on failure show an inline error and fall back to config/env.
- **SSH private keys & passphrases**:
  - Dev Tools shows **SSH private keys** (`ssh_key_paths`) in insertion order with no reorder controls. *+ Add SSH key* opens the file picker; each row supports typing a path or browsing for a replacement, and any key can be removed while at least one other key remains. Duplicate paths are rejected inline while keeping the saved order intact. Legacy `ssh_key_path` configs load as a single row and migrate to `ssh_key_paths` on edit.
  - Each row has its own passphrase status and Set, Replace, and Remove actions (no Reveal), with only one masked editor open at a time and no config or env fallback. Saving verifies the passphrase against that row's committed key, preserves whitespace exactly, and binds it to a digest of the exact key file bytes; removal checks the displayed digest. Records share Keychain account `devtools.ssh_passphrase` (existing single-key records remain readable). Changing the path list leaves saved passphrases intact; remove a passphrase before retiring its key, or delete that account in Keychain Access to clear all Sigil SSH passphrases.

### Themes and appearance
- **Contrast requirements**: All text (including secondary text and filled accent controls) must have at least **4.5:1** contrast, including on hover and with attention overlays. Indicators require at least **3:1**.
- **Blood theme specifics**: Selected rows and popover items use `#0A0A0A` on `#D94A5E` (4.80:1); filled accent controls use white on `#DC1F3A` (4.88:1). Uses monospaced result metadata and a red header droplet (header decorations appear only in an empty, wide root search with no arguments). A small dark droplet sits before the icon on a selected Blood result and active Settings sidebar item. The active hotkey recorder uses the shared selected colours. The search field stays usable at narrow sizes and decorations never cover query text, arguments, or focus.
- **Saved appearance (`[appearance]`)**: Optional `theme` and `icon_set` strings sharing the same registered IDs (`blood`, `arcane`, `astral`, `classic`, `cut-glass`, `graphite`, `industrial`, `miniatures`, `mon`, `occult`, `origami`, `risograph`, `sigils`, and `swiss`).
  - `blood` is the default, listed first in the theme gallery and right after *Match theme* in the icon list.
  - Upgrades preserve explicitly saved values. *Reset appearance* restores Blood with matching icons.
  - An absent icon override follows the theme; an explicit override stays pinned even when it matches the current theme.
  - Invalid values warn and fall back to defaults without discarding a valid sibling.
  - Applying saved appearance updates all windows immediately without restarting plugins, clearing the query, or resetting overlay lifetimes. A failed write keeps the previous saved choice active.
- **Celebrations**: Built-in `sigil` plugin provides celebration effects, each with its own command and hotkey.

### Icons and favicons
- **Symbols & icons**: `Symbol` names map to prebuilt RGBA icons in the effective set (28 pt slot; Classic uses coloured tiles with 18 pt glyphs; unknown names fall back to letters). Every command and non-content item sets a `Symbol` icon (no built-in item uses `Icon.None`). App, file, themed, and image loads are asynchronous with a fallback while loading and never block the UI thread.
- **Favicons**: Fetched only from the link's own origin (`/favicon.ico` first, then `<link rel=icon>` or `apple-touch-icon` in `<head>`). Never uses a third-party favicon service. Disk cache keys by host, refetches after 30 days, and caches failures for 1 day. Bounded to **2 in-flight fetches** and **32 pending origins**.
