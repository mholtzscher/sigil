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
   - Keep host and generation checks in the adapter; register native service groups in `services.blood`; wire dedicated concurrent workers in `app/live.blood`.
   - Plugins using existing views and effects require no changes in `shell/`.
5. **Test & verify**:
   - Test the adapter beside its implementation (see [testing.md](testing.md)).
   - For new screens, register synthetic scenes in `app/fixtures/` and keep plugin-specific setup in the adapter (see [ui-screenshots.md](ui-screenshots.md)).
   - Run `mise run sigil:ci`.

## Timed plugins

Timed plugins implement `TimedPlugin<Name, Work>` from `plugins/dispatch/timer.blood`. `timers(s)` declares named timers with absolute deadlines on the host monotonic clock, and `on_timer(mut s, name, now_ns)` returns one due timer's work; omitting a timer cancels its prior declaration. `due_timers` snapshots due timers in declaration order, at most once per name. `deliver_timer` only rechecks the name and current due deadline before returning work. Each adapter checks its own host and lifecycle gates and delivers synchronously on its live turn. The host declares one `plugin-wake` shell alarm at the earliest `timer_deadline` across timed plugins; the alarm only wakes the host.
