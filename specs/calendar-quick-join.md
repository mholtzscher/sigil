# Feature: Calendar quick join

Approved 2026-12-21 · `f3c6dce` · [Design contract](../docs/design.md)

## Problem statement

**Who:** Mac users with invitations in accounts synced to Apple Calendar.
**What:** Finding a call link takes them outside the launcher.
**Why it matters:** They need to open the right call as it starts.
**Evidence:** The user requested automatic results and direct activation without a Join command.

## Proposed solution

Calendar is off by default. When enabled on macOS, Sigil opens with ongoing meetings first, then those starting in the next 30 minutes, above normal root results. Display the event title, relative time ("Now" or "In 4 min"), and provider. Enter opens the selected call. Typing filters meetings by title or provider while ordinary search continues.

The shell injects a read-only EventKit provider into Calendar. Read all accounts synced to Apple Calendar. Keep a short-lived snapshot in memory and merge rows during root projection. This leaves normal ranking intact and lets streamer mode omit meetings entirely.

While Sigil is running, a non-focus-stealing top-center reminder popup appears by default one minute before a meeting starts, shown only while the launcher panel is hidden. Opening the launcher hides it without dismissing the occurrence; it returns when the panel closes if still due. It shows one meeting at a time, can be joined or dismissed for that occurrence only, and respects streamer mode and calendar access.

## Scope and deliverables

| ID | Outcome | Effort | Owning paths | Depends on | Acceptance |
|---|---|---|---|---|---|
| D1 | Define provider, eligibility, and row identity | M | `plugins/calendar/`, `Cargo.lock`, `docs/design.md` | Approval | A1, A2 |
| D2 | Read authorized calendars off the UI thread | L | `shell/Cargo.toml`, `shell/src/calendar/macos.rs`, `packaging/macos/Info.plist` | D1 | A3 |
| D3 | Enable, replace, and refresh Calendar | L | `shell/src/{config.rs,settings/,calendar/mod.rs}` | D1, D2 | A3, A4 |
| D4 | Merge rows, show the reminder popup, and open the selected call privately | M | `shell/src/{shell,streamer,effects,popup,reminders}.rs` | D3 | A2, A4, A5 |
| D5 | Verify integration and capture fixtures | M | `shell/src/{main,fixture,calendar_props,settings/mod}.rs`, workspace | D1–D4 | A1–A6 |

## Non-goals

No Join command, hotkey, calendar browser, event edits, direct account sign-in, cloud API, meeting history, persistent event cache, or calendar integration outside macOS. Exclude unsupported providers, generic web links, and native app URL schemes. Sigil never contacts a host to check a link.

## Types

D1, `plugins/calendar/src/lib.rs`. Use Unix seconds. Keep raw identifiers and links in memory. Omit `Debug` and serialization for event data.

```rust
pub struct Event {
    pub id: String, pub start: i64, pub end: i64, pub title: String,
    pub all_day: bool, pub cancelled: bool, pub declined: bool,
    pub url: Option<String>, pub location: Option<String>, pub notes: Option<String>,
}
pub enum Access { Unknown, Readable, Denied, Restricted, WriteOnly, Unsupported }
pub enum Failure { Access(Access), Unavailable }
pub enum Service { SlackHuddle, GoogleMeet, Teams, Zoom }
pub struct Meeting {
    pub key: ItemKey, pub title: String, pub start: i64, pub end: i64,
    pub service: Service, pub ordinal: Option<usize>, id: String, url: url::Url,
}
```

Include occurrences with `start <= now + 1800 && now < end` and `end > start`. Skip missing IDs, cancellations, all-day events, and invitations declined by the current user. An occurrence is the pair (event ID, start). Merge its destinations across duplicate records. Use "Untitled meeting" for blank titles. Assign opaque session keys, stable across refresh for the same occurrence and destination. Never reuse a retired key for a different call.

Scan the event URL, location, then notes for **all** HTTPS call links in source order. Parse complete URLs, reject credentials and nondefault ports, and compare normalized hosts. Accept these common forms:

| Provider | Host and path |
|---|---|
| Slack Huddles | `app.slack.com/huddle/<team>/<channel>` or `<workspace>.slack.com/huddle/<channel>` |
| Google Meet | `meet.google.com/abc-defg-hij` with that letter pattern |
| Microsoft Teams | `teams.microsoft.com` or `teams.live.com` with `/l/meetup-join/<nonempty path>` or `/meet/<digits>` |
| Zoom | `zoom.us` or its subdomains with `/j/<digits>`, `/s/<digits>`, `/wc/join/<digits>`, or `/my/<name>` |

Emit one row per distinct parsed URL within each occurrence. Keep the first copy of a repeated URL. Preserve encoded paths, queries (including passcodes), and fragments when comparing and opening destinations. Different passcodes remain distinct. The same URL in another occurrence gets its own row. Drop source text after extraction.

When a provider has multiple destinations in one occurrence, set `ordinal` to its one-based position in discovery order and display "Zoom 1", "Zoom 2", for example. Otherwise omit the number. Keep URLs and passcodes out of labels. A change in ordinal never changes the selection key.

D3, `shell/src/calendar/mod.rs`. Each installed instance owns a fresh shared snapshot.

```rust
struct Snapshot { generation: u64, access: Access, meetings: Vec<Meeting> }
```

`[plugins.calendar] enabled = true` opts in. Missing or invalid `enabled` values leave Calendar off. Add `calendar` to `PLUGINS`, with the Enabled switch plus a reminder choice. Initialize `Config::disabled` with Calendar and remove it on explicit true. Default the schema switch to false. Save explicit true and reset to off.

`reminder_seconds` is a string: `"off"` or `"0"`, `"30"`, `"60"`, `"120"`, `"300"`, or `"600"`, defaulting to `"60"` when absent; Settings presents Off, At start, 30 seconds, 1, 2, 5, or 10 minutes. An invalid `reminder_seconds` value or an unsupported key is a section error and fails closed: Calendar stays off, with no rows or popup. Other plugins retain their defaults. No event storage or migration.

## Interfaces

D1 defines the boundary in `plugins/calendar/src/lib.rs`. D2 implements it in `shell/src/calendar/macos.rs`. Only owned Rust values cross the worker boundary.

```rust
pub trait Provider: Send + Sync + 'static {
    fn access(&self) -> Access;
    fn request(&self, done: Box<dyn FnOnce(Result<Access, Failure>) + Send>);
    fn events(&self, from: i64, until: i64) -> Result<Vec<Event>, Failure>;
}
pub fn select(events: Vec<Event>, now: i64, previous: &[Meeting]) -> Vec<Meeting>;
pub fn rows(meetings: &[Meeting], query: &Query, now: i64) -> Vec<Hit>;
pub fn destination(meeting: &Meeting, now: i64) -> Option<&str>;
```

Follow Apple's [Accessing the event store](https://developer.apple.com/documentation/eventkit/accessing-the-event-store). Keep one store on a serial worker. On macOS 13 use `requestAccess(to: .event)` and `.authorized`. On 14+ use `requestFullAccessToEvents` and `.fullAccess`. Write-only access cannot read events. Request once on explicit enable when unknown or eligible for upgrade. Never prompt on search, startup, or from the reminder popup. Show blocked access and **System Settings → Privacy & Security → Calendars** guidance in Calendar settings. Full access is the macOS permission required to read events. Never write to EventKit. Check access before each read. Query all calendars for occurrences overlapping `[now, now + 1801)` so ongoing calls count. Linux returns `Unsupported` without linking EventKit.

```diff
diff --git a/packaging/macos/Info.plist b/packaging/macos/Info.plist
@@
   <key>LSMinimumSystemVersion</key><string>13.0</string>
+  <key>NSCalendarsUsageDescription</key><string>Show current and upcoming meetings and open their call links in Sigil.</string>
+  <key>NSCalendarsFullAccessUsageDescription</key><string>Show current and upcoming meetings and open their call links in Sigil.</string>
```

D3: `settings/store.rs::plugin` constructs `Calendar::new(provider: Arc<dyn Provider>, state: Arc<Mutex<Snapshot>>)`. Define `Calendar` in `shell/src/calendar/mod.rs`. Pass the same state through the installed settings result to `Shell::apply_settings` and startup. Keep permission requests separate from manifest construction. Inject an inert provider in fixtures.

`Plugin::start` warms authorized data. `Event::PanelShown` triggers an immediate refresh. While Calendar is enabled, it refreshes every 60 seconds even when the panel is hidden. The shell updates the root list only when the panel is visible. Coalesce pending reads. Check request generation and active instance before replacing the snapshot. Wake the shell, reproject on the next visible UI tick, and evaluate the reminder popup on wake — shown only while the panel is hidden; opening the panel hides it without dismissal, and it returns on close if still due. Clear on denial, failure, disable, or stop. Retry on the next refresh. Discard late completions. Never wait on EventKit in the UI.

The reminder popup uses the same readable snapshot while the app is running. It is shown only while the launcher panel is hidden: opening the launcher hides it without dismissing the occurrence, and it returns when the panel closes if still due. It becomes eligible at `start - reminder_seconds`, shows one meeting at a time in a non-focus-stealing top-center popup, and stays joinable until the earlier of `end` and `start + 300`. With one destination it joins directly; with several, the provider links are selectable in the popup. Dismissing suppresses only that occurrence. Streamer mode or non-readable access hides it. Joining rechecks streamer mode, access, active instance, opaque key, and time, opens once, and follows the same sanitized-failure and no-logging rules as launcher opening.

D4: `Shell::collect` already inserts update rows and appends errors. Keep `root_hits` unchanged. Project Calendar ahead of those hits on the root only. Within each time group sort occurrences by start, title, then stable occurrence identity. Keep destinations in discovery order within each occurrence. Round positive minutes up. For typed queries use case-insensitive substring matching on title or provider only. Mark items sensitive and use `Run::Plugin` with the opaque key.

```diff
diff --git a/shell/src/streamer.rs b/shell/src/streamer.rs
@@
     pub(super) fn project_root(&mut self) {
         let mut hits = self.root_hits.clone();
+        if !self.streamer {
+            hits.splice(..0, self.calendar_rows());
+        }
         if self.streamer {
diff --git a/shell/src/effects.rs b/shell/src/effects.rs
@@
         self.begin_action();
+        if item.plugin == sigil_core::PluginId("calendar") {
+            return self.open_meeting(&item.key, tx);
+        }
         if item.plugin == crate::streamer::ID
```

`Shell::calendar_rows(&self) -> Vec<Hit>` reads the active snapshot using the displayed query. Reproject on show. Select the first meeting on initial presentation. On a cold read, take that default only if the user has not interacted since opening. After navigation, pointer selection, or typing, preserve the selected `ItemRef` via `Selection::replace`. Fall back to the first row if the selection disappeared. Keep query-edit deferral. Never reset selection for a timer refresh.

`Shell::open_meeting(&mut self, key: &ItemKey, tx: &mut Tx)` checks root, streamer mode, current instance, access, key, and time again. Reject stale actions. Open once via `tx.open_url`, hide on success, and show only "Couldn't open meeting" on failure. Return before `history.record` and `pending_save`. Avoid the generic `Effect::OpenUrl` error string because it can include the URL. Never log event fields, keys, or native error details. Streamer mode removes entire rows immediately, including on view pop and late refresh.

**Approval boundary:** No new core public API is proposed. The root reviewer accepts shell projection and opt-in configuration as approved. Record both in `docs/design.md` after approval. Any new public core hook requires separate root approval before implementation.

## Project layout

```text
.
├── Cargo.lock                         modify D1–D2 dependencies
├── docs/design.md                     modify D1 approved contract
├── plugins/calendar/                  new D1 workspace member via plugins/*
│   ├── Cargo.toml                     new sigil-calendar dependencies
│   └── src/
│       ├── lib.rs                     new provider, selection, rows
│       └── props.rs                   new eligibility and parser properties
├── packaging/macos/Info.plist         modify D2 usage descriptions
└── shell/
    ├── Cargo.toml                     modify D2 plugin and macOS bindings
    └── src/
        ├── calendar/
        │   ├── macos.rs               new D2 EventKit adapter
        │   └── mod.rs                 new D3 lifecycle and shared snapshot
        ├── config.rs                  modify D3 opt-in parsing
        ├── settings/
        │   ├── mod.rs                 modify D3 registration, D5 scenes
        │   ├── ui.rs                  modify D3 access guidance
        │   ├── store.rs               modify D3 construction and save
        │   └── desktop.rs             modify D3 installation and permission trigger
        ├── shell.rs                   modify D4 presentation and selection
        ├── streamer.rs                modify D4 root projection
        ├── effects.rs                 modify D4 private activation
        ├── popup.rs                   modify D4 reminder popup window
        ├── reminders.rs               modify D4 reminder scheduling
        ├── main.rs                    modify D5 modules and scenes
        ├── fixture.rs                 modify D5 synthetic meetings
        └── calendar_props.rs          new D5 fake provider and lifecycle tests
```

## Acceptance criteria

- [ ] A1. Include ongoing events and starts at +1800 seconds. Exclude +1801, ended, cancelled, declined, and all-day events. Show one row per distinct supported destination per occurrence.
- [ ] A2. Opening shows ongoing then upcoming meetings. Distinguish same-provider options. Typed matches use title or provider. No calls leaves ordinary hits unchanged.
- [ ] A3. Calendar starts off. Enabling reads Apple Calendar synced accounts on macOS only. Settings round-trip opt-in and `reminder_seconds` (`"off"`, `"0"`/`"30"`/`"60"`/`"120"`/`"300"`/`"600"`, default `"60"`). Only explicit enable can prompt; the popup never prompts. Unsupported or blocked providers return no rows and no popup; an invalid `reminder_seconds` or unsupported key fails closed (Calendar off).
- [ ] A4. Refresh preserves selection. No stale completion restores a retired row or exposes meetings in streamer mode.
- [ ] A5. Enter opens only the selected valid URL once with its passcode intact. Failed and stale actions expose no event data. Calendar never records usage. The popup (shown only while the panel is hidden, one meeting at a time) joins a single destination directly or a selected provider link, dismisses only its occurrence, is hidden while the launcher is open without dismissal and returns on close if still due, ends at the earlier of end and start + 300, and is hidden by streamer mode and non-readable access.
- [ ] A6. Workspace checks pass and fixture captures show legible rows, reminder popup, and settings.

## Validation plan

| Acceptance | Check | Expected result | How to run | Prerequisites |
|---|---|---|---|---|
| A1–A2 | Generate ongoing, end = now, +1800/+1801, cancelled, declined, all-day, and recurring events | Exact eligible occurrences and time order | `env -u RUSTUP_TOOLCHAIN cargo test -p sigil-calendar` | Local |
| A1–A2 | Mix all four providers and every listed format across URL, location, and notes. Repeat links, vary passcodes, include misleading hosts, and filter by title or provider | One row per destination per occurrence, numbered alternatives, intact encoded URLs, no false hosts | `env -u RUSTUP_TOOLCHAIN cargo test -p sigil-calendar` | Local |
| A3–A5 | Generate enable, show, type, navigate, reorder same-provider links and jobs, expire, deny, fail, toggle streamer, stop, replace, activate, reach each reminder boundary, dismiss an occurrence, and make several meetings eligible | Assert no reads or permission prompt before opt-in, stable selected destination, exact opener URL, sanitized errors, no event files, unchanged frecency, exactly one popup, dismissal affecting only its occurrence, no popup while the launcher is open (restored on close if still due, without dismissal), and no popup in streamer mode or without readable access | `env -u RUSTUP_TOOLCHAIN cargo test -p sigil calendar` | Local fake provider, clock, opener, temporary data directory |
| A3 | In a packaged test app on 13 and 14+, enable, grant, revoke, and reopen with synthetic invitations in two synced accounts | Correct prompt, rows from both accounts after grant, no row after revocation | Manual on isolated test accounts | External Mac access |
| A6 | Run formatting, Clippy, workspace tests, and fixture review | Clean checks, no clipping or private content | Follow [AGENTS.md](../AGENTS.md) with proposed `calendar` and `calendar-streamer` launcher scenes and `calendar` settings scene | Local, PR captures before and after |

Use `tear-pbt` v0.4.0 with repository budgets, scratch-only planted failures, replay, and nightly run. Use a tear model if operations must overlap. Automated tests never access real calendars, keychains, browsers, or the network.

## Risks and mitigations

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| A refresh changes the Enter target | Medium | High | Stable keys, selection retention, activation checks |
| A URL leaks through history or errors | Medium | High | Opaque payload, early return, fixed failure text |
| A new selector runs on macOS 13 | Medium | High | Runtime availability check and packaged tests on both versions |

## Trade-offs made

| Chose | Over | Because |
|---|---|---|
| Shell projection | Global score changes | Ordinary results keep their order and full search budget. |
| Local EventKit read | Cloud account integration | Calendar already manages account access. |

## Open questions

No open product decisions. Approved for implementation.

## Success metrics

One Enter opens the selected destination, including when two links share a provider. Generated refresh sequences produce zero selection changes while the selected key survives, zero Calendar history records, and zero visible meeting rows in streamer mode.
