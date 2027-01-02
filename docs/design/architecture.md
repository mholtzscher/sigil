# Architecture and core contract

Back to [Docs](../README.md).

## Product and platforms

- **Built-in plugins:** See the plugin catalog in [plugins.md](plugins.md). The shell also provides built-in items (Quit Sigil, streamer mode, Settings, updates, launch at login, and celebrations).
- **Supported platform:** macOS-only (macOS 15 or newer on Apple Silicon).

## Layout and boundaries

- **Workspace:** `workspace.blood` declares the Blood toolchain; `mise.toml` and `mise.lock` pin Blood and Go; `package.lock` records Blood package revisions.
- **`core/` (`sigil_core`):** Data types, registry, search, frecency, settings schema, and privacy policy. No UI dependencies.
- **`core/store/` (`sigil_store`):** Config, history, streamer persistence, and atomic private writes.
- **`shell/` (`sigil`):** The app entry point (`sigil.main`), the offline headless fixture entry point (`sigil.fixture.main`), window drawing, and headless rendering. Depends on the runtime and shared services; has no plugin package dependencies and cannot read private instance or frame storage.
- **Root package (`runtime`):** Compiles `app/`, `plugins/dispatch/`, and `plugins/<name>/runtime/` together. `app/` owns the application loop, worker lifetimes, effect execution, window state, hotkeys, config, and Settings. The live loop is split across `app/live.blood` (lexical `scope`/`fork`/`join` lifecycle and top-level loop), `app/live_workers.blood` (generic `Pipe<T>`/`Duplex<Req, Rep>` channel bundles, `SessionHandoff`, app-owned `LiveWorkers`, pre-join background-pool close, secret wiping, and explicit release), `app/live_turn.blood` (boot/teardown UI helpers, `turn_dispatch_activation`, and `run_live_turn`), and `app/live_setup.blood` (window specs, session config, recording, and host retirement). Plugin-owned worker buses (`ScriptBus`, `PluginBuses`, Quicklinks handoff, AWS, message, and calendar channels plus their pre-join closes, queue wiping, and release) live in `plugins/dispatch/workers.blood`. Multi-plugin background dispatch lives in `plugins/dispatch/bg_pool.blood` (shared 3-worker `BgPool` for preview decode, favicon resolution, GitHub refresh, GIF search, GIF download, and GIF media decode with generic `PluginId`-keyed cooperative cancellation). The shell supplies the draw callback. Only runtime tests depend on `shell/` to exercise real rendering.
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
- **Runtime slot, worker RPC & timer lifecycle (`plugins/dispatch/`)**: Built-in plugins share one `PluginId`-keyed static descriptor (`Registration` in `registration.blood`), track in-flight worker toggles centrally in `Panel.plugins.slots` (`Map<PluginId, PluginSlot>` in `slot.blood`) so FIFO ack accounting (`expected_replies` + `PluginSlot.pending`), superseded-ack skipping (`slot_step_ack` + `slot_decide`), fail-closed reporting (`PluginId.fail_closed`), root-search host stamping (`RootStamps` + `bind_root_stamps` into `Panel.plugins.roots`), shared root/view activation guards (`slot_root_activation_ok`, `slot_pre_view_ok`, `slot_dispatch_view_ok`), and host retirement (`retire_host_on_panel` -> `retire_on_panel` + `Panel.timers.retire`) share one contract. Host-scoped registry worker RPCs travel through the single `WorkerRequest.PluginJob` / `WorkerReply.PluginReply` envelope (`worker_protocol.blood`), per-turn plugin hooks, worker dispatch wrappers, and `plugin-wake` timer syncing live in `plugins/dispatch/turn.blood`, plugin-owned worker buses live in `plugins/dispatch/workers.blood`, and plugin monotonic deadlines live exclusively in `Panel.timers` (`TimerQueue` in `timer.blood`), auto-disarm on `take_due_*`, and feed a single zero-allocation `plugin-wake` alarm.
- **Inline arguments**: Root search accepts inline argument values; plugins validate count, required values, and dropdown choices before acting. Argument values never enter frecency history (only gated root search text may).

### Ranking types
- **`Query`**, **`Hit { item, stratum, score }`**, and **`Stratum`** ordered lowest to highest: `Typo` < `Normal` < `Latched` < `Suggested`. `Stratum` is a non-compensable tier.
