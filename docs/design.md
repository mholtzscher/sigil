# Sigil design contract

Sigil is a keyboard-driven launcher written in Blood. This document and the topic specs under [`docs/design/`](design/) are the behavioral contract for writers; deviations need approval.

## Document map

Read the spec for the area you change before writing code:

| Area | Spec |
| --- | --- |
| Architecture, package boundaries, core types | This file (`docs/design.md`) |
| Search, frecency, privacy / streamer mode, dates | [`docs/design/search-and-privacy.md`](design/search-and-privacy.md) |
| Shell panel, views, Settings, secrets, themes, icons | [`docs/design/shell-and-settings.md`](design/shell-and-settings.md) |
| All 11 plugins, encrypted messages, adding a plugin | [`docs/design/plugins.md`](design/plugins.md) |
| HTTPS / TLS 1.3, update verification, auto-updates | [`docs/design/network-and-updates.md`](design/network-and-updates.md) |
| Retained (paused) Linux behavior | [`docs/design/linux.md`](design/linux.md) |

Related guides: [testing.md](testing.md), [ui-screenshots.md](ui-screenshots.md), [releasing.md](releasing.md).

## Product and platforms

- **Built-in plugins (11):** Apps, AWS Environments, Calendar, Clipboard History, Dev Tools, Emoji, GIF Search, GitHub, Processes, Quicklinks, and Scripts. The shell also provides built-in items (Quit Sigil, streamer mode, Settings, updates, launch at login, and celebrations).
- **Supported platform:** macOS 15 or newer on Apple Silicon.
- **Linux (paused):** Linux support, CI, and packaging are paused; retained Linux behavior is documented in [`docs/design/linux.md`](design/linux.md).

## Layout and boundaries

- **Workspace:** `workspace.blood` declares the Blood toolchain; `mise.toml` and `mise.lock` pin Blood and Go; `package.lock` records Blood package revisions.
- **`core/` (`sigil_core`):** Data types, registry, search, frecency, settings schema, and privacy policy. No UI dependencies.
- **`core/store/` (`sigil_store`):** Config, history, streamer persistence, and atomic private writes.
- **`shell/` (`sigil`):** The two program entry points, window drawing, and headless rendering. Depends on the runtime and shared services; has no plugin package dependencies and cannot read private instance or frame storage.
- **Root package (`runtime`):** Compiles `app/`, `plugins/dispatch/`, and `plugins/<name>/runtime/` together. `app/` owns the application loop, worker lifetimes, effect execution, window state, hotkeys, config, and Settings. The shell supplies the draw callback. Only runtime tests depend on `shell/` to exercise real rendering.
- **`host/` (`sigil_host`):** Narrow C and Objective-C bindings for platform calls. Keep platform and library calls behind host services; add a thin native binding only for a capability stock Blood lacks. Unsupported capabilities fail closed with the existing HUD or error text.
- **`https/` (`sigil_https`):** Provider-facing transport contract and live TLS 1.3 layer.
- **`message/` (`sigil_message`):** Encrypted-text operations over a pinned reference `age` library. It is **not** a plugin: it registers no commands, publishes no items, and owns no catalog slot.
- **`plugins/<name>/`:**
  - `model/` is a separate pure-Blood package returning data, never drawn elements.
  - `runtime/` owns the live adapter (plugin-specific jobs, settings decoding, input handlers, synthetic fixture builders). A plugin writes only its own catalog slot; the core registry merges catalogs at search time.
- **`assets/`:** Prebuilt asset data consumed by the shell; builds never regenerate artwork.

## Core data contract

These are the real Blood types in `core/`. Writers may add private helpers, not public surface, without approval.

### Identity and items
- **`ItemRef { plugin: str, key: str }`**: Wire form `plugin/key`, split on the first slash. Keys starting with `command/` are reserved for registry command items; the registry drops plugin publishes and suggestions that use such a key.
- **`CommandRef { plugin: str, command: str }`**: Identifies a command.
- **`Item`**: `id`, `title`, optional `subtitle`, `keywords`, `icon`, `accessories`, optional `attention`, inline `arguments`, and non-empty `Actions` (primary action is always first). `Item.sensitive` holds an optional stand-in label shown instead of `title` in streamer mode.
- **`Run`**: Either an `Effect` or an opaque plugin payload string.

### Effects, clips, icons, and screens
- **`Effect`**: `Open`, `OpenUrl`, `Reveal`, `Copy`, `Paste`, `OpenCommand`, `Hud`, `SensitiveHud { text, masked }`, `Close`, `Pop`, `EditInput`, and `ToggleStreamerMode`. `SensitiveHud` shows `text` normally and `masked` in streamer mode.
- **`Clip`**: Text, HTML, PNG bytes, files, a URL, custom byte types, source app, and a `concealed` flag.
- **`Icon`**: `None`, `App`, `File`, `Themed`, `Emoji`, `Image`, `Favicon`, and `Symbol`. `ImageSrc` is a URL, a file, or in-memory `Bytes { id, data }` where `id` is a stable content hash.
- **`Screen`**: List, grid, detail, or form. `Detail` holds markdown, an optional image, and `Metadata` rows (a sensitive metadata row keeps its key and masks its value in streamer mode).

### Registry, manifests, and plugin lifecycle
- **`Manifest`**: Plugin `id`, `name`, `commands`, and `subscriptions` (`Clipboard`, `PanelShown`). Events are `ClipboardChanged(Clip)` and `PanelShown`. The registry publishes each command as a root item in its own slot, so plugin publishes never erase commands.
- **`Outcome`**: `Outcome.Done(effects)` or `Outcome.Push(ViewRequest)`. An empty `Done` is a no-op and does not hide the panel.
- **`Host`**: Carries the owning plugin ID. `Registry.publish` replaces only that plugin's catalog and wakes the shell. A host for a retired (replaced) instance is inert and cannot publish or emit.
- **Replacement safety**: The registry forbids duplicate plugin IDs. During replacement, nothing routes to the retiring instance: actions return a "try again" HUD, events queue for the new instance, and views bound to the replaced plugin close when replacement completes. Cached effect actions remain executable because effects are plain data.
- **Inline arguments**: Root search accepts inline argument values; plugins validate count, required values, and dropdown choices before acting. Argument values never enter frecency history (only gated root search text may).

### Ranking types
- **`Query`**, **`Hit { item, stratum, score }`**, and **`Stratum`** ordered lowest to highest: `Typo` < `Normal` < `Latched` < `Suggested`. `Stratum` is a non-compensable tier.
