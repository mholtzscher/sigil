# Adding a plugin

Back to [Docs](../README.md). See [Plugins contract](../design/plugins.md) and [Architecture](../design/architecture.md).

Built-in plugins use compile-time metadata and explicit typed dispatch. Registration reserves a catalog slot and describes Settings; the adapter controls when the slot becomes active and what it publishes.

1. **Create the model package** in `plugins/<name>/model/` (model, manifest, optional settings schema, and tests). Add the package to `workspace.blood` and root `package.blood`, granting only the capabilities it uses.
2. **Register it** in `plugins/dispatch/registration.blood`:
   - Add a `registration(id)` case and include the same ID (matching the manifest ID) in `registrations()` in worker slot order.
   - Set `settings_order` for a sidebar page, `switch_only` for a section accepting only `enabled`, and `default_enabled: false` for opt-in plugins.
   - Keep manifest and schema factories free of I/O.
3. **Wire catalog & worker requests** (for catalogs using built-in effects such as Copy):
   - Add a typed request in `worker_protocol.blood` and send it from `configure_sessions` in `config.blood` at startup and on reconfiguration.
   - Route it in `worker.blood` to an adapter in `plugins/<name>/runtime/` under `namespace runtime`.
   - Call `manifest_toggle` to enable or retire the slot and `worker_publish` with the ready host on success (see `app/worker_tests.blood` for an end-to-end example).
4. **Add custom dispatch only as needed**:
   - Wire state, hotkey routing, custom activation, and reply handlers in `plugins/dispatch/`.
   - Keep host and generation checks in the adapter; register native service groups in `services.blood`; wire dedicated concurrent workers through `app/live_workers.blood`, `app/live_turn.blood`, and the `scope` block in `app/live.blood`.
   - Plugins using existing views and effects require no changes in `shell/`.
5. **Test & verify**:
   - Test the adapter beside its implementation (see [testing.md](testing.md)).
   - For new screens, register synthetic scenes in `app/fixtures/` and keep plugin-specific setup in the adapter (see [ui-screenshots.md](ui-screenshots.md)).
   - Run `mise run sigil:ci`.

## Dedicated workers and live turn orchestration

Keep `run_live` in `app/live.blood` as a thin top-level lifecycle coordinator — do not inline channel setup, turn phases, or release boilerplate into `run_live`:

- **Channel & bus lifecycle (`app/live_workers.blood`, `plugins/dispatch/bg_pool.blood`)**: Route short-lived, stateless or epoch-cancellable I/O and decode jobs (preview decode, favicon resolution, GitHub refresh, GIF search, GIF download) through the shared 3-worker `BgPool` (`BgJob` / `BgDone` / `BgBus` + generic `PluginId`-keyed `BgCancel` cooperative cancellation) instead of adding new permanent worker threads. For truly isolated workers (long-running scripts, OAuth device polling, EventKit prompts, real-time renderers, or linear `ConfigFile` owners), use `Pipe<T>` / `Duplex<Req, Rep>` inside `LiveWorkers` and pass non-`Shareable` handles via `SessionHandoff`.
- **Lexical `scope` / `fork` and teardown order (`app/live.blood`)**: Keep `fork` and `Task.join_ok` lexically inside `run_live`'s `scope` block so task lifetimes stay statically bounded. Preserve the exact shutdown sequence:
  1. Celebration worker (cap-1 `Duplex`: close sink, join, `drain_and_release_celebration`).
  2. Update workers (`begin_update_shutdown` stops transport and closes sinks, join fetch/restart workers, then `finish_update_quit` installs/retires stages).
  3. Bounded/blocking pre-join closes (`close_pre_join` closes message sinks, script lanes, cancels/drains `BgBus` with `begin_bg_shutdown`, and disarms/stops Calendar) **before** joining script, calendar, message, and `bg_worker1..3` — preventing bounded-channel deadlocks and aborting queued jobs — followed by `wipe_message_queues`.
  4. GIF media pool close/join, then release `ScriptBus` and the media `Duplex`.
  5. Discard Quicklinks pending state, send `.Stop` and join registry, AWS, and credential workers, wiping credential queues (`wipe_credential_queues`).
  6. `release_live_workers` releases every remaining sink and channel (including `release_bg_bus` defense-in-depth job wipe, `qo_wipe_reply`, and unconsumed `ConfigFile` handoffs), followed post-scope by `release_window_caches`.
- **Turn orchestration (`app/live_turn.blood`)**: Add per-turn plugin drains, post-turns, or pumps to the matching numbered phase inside `run_live_turn` (or `turn_dispatch_activation` for activation effects) rather than expanding the loop in `app/live.blood`.

## Plugin lifecycle and host retirement (`PluginSlot`)

Do not hand-roll raw `pending: u64` counters, ad-hoc FIFO ack guards, or manual `retire_on_panel` + focus boilerplate in new plugins. Use the shared lifecycle primitives in `plugins/dispatch/slot.blood`, canonical `PluginId` in `plugins/dispatch/worker_providers.blood`, and unified worker slots in `plugins/dispatch/worker_protocol.blood`:

- **Canonical `PluginId` & `SetToggle`/`SetSlotDone`**: All built-in plugins share one `PluginId` enum (`Apps`, `Github`, `Aws`, `Gif`, `Calendar`, `Emoji`, `Processes`, `Quicklinks`, `Scripts`, `Devtools`, `History`). Manifest-only enable/disable/restart toggles send `WorkerRequest.SetToggle { plugin: PluginId, enabled, restart }`, and every `Host`-returning slot replies with `WorkerReply.SetSlotDone { plugin, ready, failed }`, handled via `finish_slot_ack` in `replies.blood`. Only plugins returning custom worker sessions (`Quicklinks`, `Emoji`) need dedicated reply variants.
- **Per-frame state (`PluginView`)**: Store per-frame plugin state as one variant of `enum PluginView` in `plugins/dispatch/plugins.blood` (never add parallel `Option` fields on frames).

- **FIFO registration slot**: Store `pub slot: PluginSlot = PluginSlot {}` on the plugin's `*Instance` struct.
  - Send registration toggles through `slot.send(mut s.expected_replies, sink, req)` so `slot.pending` and `Panel.expected_replies` advance together only on a successful send.
  - Consume worker acks through `slot.receive_ack(mut s.expected_replies, mode)` with `AckMode.Strict` (ignore unsolicited acks when `pending == 0` before touching `expected_replies`) or `AckMode.Counted` (always account `expected_replies` and saturate `pending` at 0). Only `.Final` may install, disable, or fail closed; `.Superseded` acks must return without mutating session state.
  - Resolve final acks with `slot_decide(current_host, desired, expected_plugin_id, ready, failed, policy)` (`ReadyPolicy.RequireReady` vs `ReadyPolicy.AllowDisable`) to handle fail-closed, disable, wrong-plugin, unchanged-host (`.Keep`), and host-replacement (`.Install`) uniformly.
  - Bind root-search host stamps with `root_reply_accepted(s, generation)` + `slot.bind_root(installed, stamp)`.
- **Centralized host retirement**: Always retire hosts through `retire_host_on_panel` / `retire_optional_host` (or `retire_on_panel` + `provider_pop_focus` when a pure panel helper returns `(popped, refresh)`). `retire_on_panel` automatically calls `s.timers.retire(host)`, cancels pending activations from the retired host or its descendant frames, pops its frame stack, and preserves any root refresh. (Plugins with no view frames, such as Calendar, must still call `s.timers.retire(host)` directly on disarm or replacement.)
- **Global hotkey routing (`plugins/dispatch/plugin_commands.blood`)**: Hotkey-routable plugins register on `PluginId` (`slot`, `requires_settled`, `installed_host`, `has_global_command`) so `open_provider_fresh`, `provider_global_command`, `provider_session_installed`, `provider_startup_pending`, and `replay_provider_global` all share one definition.
- **Fail-closed reporting**: Use `slot_fail_closed(mut s, global_target, id, label)` to drop any deferred global hotkey ticket and record the standard Settings error message.

## Timed plugins

Timed plugins must route all monotonic deadlines through `Panel.timers` (`TimerQueue` in `plugins/dispatch/timer.blood`):

- Declare a plugin-owned `Copy + Eq` timer enum and wrap it in one variant of `TimerKey` in `plugins/dispatch/timer.blood`.
- Arm, update, and cancel deadlines with `Panel.timers.arm` / `sync` / `cancel` keyed by `(TimerOwner.Plugin(host), TimerKey)` (or `TimerOwner.Shell` only for shell-wide timers). Do **not** add raw `*_deadline_ns` / `*_next_ns` fields on `Panel` or plugin instances, and do **not** add per-plugin `sh.at(...)` alarms in `timing.blood`.
- Fire due timers via `TimerQueue.take_due_one` / `take_due_for`, which remove fired entries on pop so no stale deadline can stall other plugins or pin the shared wake alarm.
- `TimerQueue.retire(host)` (called automatically by `retire_on_panel` and on Calendar disarm/replacement) drops every timer for a retired `Host`.
- `timing.blood` declares a single `plugin-wake` shell alarm at `Panel.timers.next_deadline()` with zero per-frame allocations.
