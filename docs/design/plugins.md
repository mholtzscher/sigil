# Plugins

Back to [Docs](../README.md). To wire a new built-in plugin, see [adding-a-plugin.md](../guides/adding-a-plugin.md).

## Plugin overview

| Plugin | ID | Default enabled | Notes |
| --- | --- | --- | --- |
| Apps | `apps` | Yes | Scans macOS app bundles |
| AWS Environments | `aws` | Yes | OIDC device flow + Portal SSO roles |
| Calendar | `calendar` | **No** (opt-in) | macOS EventKit meetings + reminder popup |
| Clipboard History | `clipboard` | Yes | All items sensitive; SQLite + incognito mode |
| Dev Tools | `devtools` | Yes | UUID, JWT, Timestamp, URL, JSON, Base64, Case, Encrypted messages (`sigil_message`) |
| Emoji | `emoji` | Yes | 12-column grid, recents, skin tones |
| GIF Search | `gif` | Yes | Klipy provider, LRU disk cache |
| GitHub | `github` | Yes | Repos + PRs via GraphQL, disk snapshot |
| Letterbox | `letterbox` | Yes | Screen region sharing via Mirror window or Virtual Display (ScreenCaptureKit) |
| Processes | `processes` | Yes | Ports, inspect, safe PID termination |
| Quicklinks | `quicklinks` | Yes | Config + saved templates |
| Scripts | `scripts` | Yes | `@sigil` / `@raycast` script runner |

---

## Apps

- Scans on a background worker at startup and publishes; rescans on panel show when the last scan is older than **60 seconds**.
- **macOS scan paths**: `*.app` bundles in `/Applications`, `/Applications/Utilities`, `/System/Applications`, `/System/Applications/Utilities`, `/System/Library/CoreServices/Applications`, and `~/Applications`, plus `Finder.app` explicitly. Never descends into a bundle and never scans `CoreServices` itself.
- Title is the bundle folder stem; key is the bundle path. Duplicate titles are allowed (deduplication is by key only).
- Primary action opens the path; extra actions reveal in Finder and copy the path.

## AWS Environments

- Lists assigned accounts and roles. A case-insensitive `aws <terms>` prefix in root search opens the list prefilled with `<terms>`.
- **Settings**: `start_url`, `region`, `default_console_region` (blank values count as unset). Sync requires an HTTPS portal URL (no credentials, query, or fragment; trailing slashes stripped) and a valid AWS region name (≤ 32 chars).
- **Manual sync**: Runs OIDC device flow on `oidc.{region}.amazonaws.com`, then pages Portal assignments on `portal.sso.{region}.amazonaws.com` (China regions use `.amazonaws.com.cn`). Client secrets, device codes, and tokens live in memory only for that sync. Cancellation and plugin replacement invalidate pending work.
- **Caching & errors**: Successful sync atomically replaces the versioned cache in the cache directory and publishes one item per distinct account and role. Repeated page token, page-limit exhaustion, or cache-write failure fails the sync; a failed sync keeps the previous catalog under a warning and shows no success HUD.
- **Actions**: Open and Copy build the console URL from `start_url` with encoded account, role, and optional regional destination.

## Calendar

- **Permissions (macOS 15+)**: Only an explicit enable in Settings → Calendar can prompt for full calendar access. A blocked state points to System Settings → Privacy & Security → Calendars.
- **Refresh**: A serial worker checks access before reading at startup and on panel show, and refreshes every **60 seconds** while enabled (even with panel hidden). Updates the root list only while visible, coalesces reads, and discards stale completions. Denial, failure, disable, or stop clears the in-memory snapshot.
- **Root display**: Prepends meetings without changing ranking or result limits. Ongoing meetings precede meetings starting within **30 minutes**; meetings starting within **5 minutes** carry `TimeSensitive` attention. One row per occurrence regardless of destination count; query filters by substring on title or any provider.
- **Selection**: First meeting is the initial selection (a late first read may select it only before user interaction). Refresh preserves selection by opaque key and falls back to the first row.
- **Joining**: Enter with one destination opens it; with several, opens a picker (Up/Down move highlight, Enter opens, Escape dismisses without clearing query). Opening rechecks view, streamer mode, active instance, access, destination key, and time, and opens exactly once. Failure shows only `"Couldn't open meeting"`.
- **Reminder popup**: Shows only while panel is hidden (default 60 s before start; settings: Off, At start, 30 s to 10 min). Takes no focus, shows one meeting at a time, stays joinable until the earlier of meeting end or 5 minutes after start. Showing the launcher hides the popup without dismissing; Dismiss suppresses only that occurrence.
- **Privacy**: Never logs event data and never records meeting usage. Invalid reminder settings fail closed (no rows, no popup).

## Clipboard History

- **Capture**: Subscribes to clipboard changes only while enabled. Reads text, HTML, PNG bytes, files, URL, and offered types into a `Clip`. Sets `concealed` for concealed, transient, auto-generated types, and password-manager `secret` hints. On macOS, source app is the frontmost app's bundle ID. Drops HTML over **1 MiB**.
- **Suppression & limits**: Suppresses Sigil's own Copy/Paste by recording clipboard revision and ignoring events at or below it (a superseded write is not a failure; only the final write decides feedback). Skips concealed entries, ignored apps, empty entries, text over **1 MiB**, and images over **25 MiB**.
- **Deduplication & precedence**: Content-only identity — text on exact bytes, images on decoded pixels + width + height, files on ordered path list, URLs on string. Repeat copies and history uses bump last-used time (never backwards) and move the entry to the top. Multi-form precedence: image → files → URL → text (keeping text for search and preview).
- **Storage & retention**: SQLite (`secure_delete` on) in plugin data dir (`0700` dir, `0600` DB and image files), with PNG images stored atomically by content hash. Retention prunes by age (default **30 days**) and optional count (`0` = no limit), whichever hits first, and deletes orphaned image/thumbnail files; one prune path runs at start, after capture, and on panel show.
- **Incognito mode**: Persisted flag with command, menu toggle, and optional hotkey. New entries stay in memory only (bounded by same age/count), never written to disk, never touching saved entries' timestamps, and deduplicated only against other incognito entries. Turning incognito off or quitting discards all incognito entries. (A clipboard read finishing after a toggle stores under the new mode.)
- **List, preview & actions**:
  - Lists incognito entries first (newest first), then saved entries by last-used time. Filters case-insensitively across text, URL, and file names; images match `"image"`. Titles: first line of text, image size, file names, or URL; subtitles: relative times. Long texts keep a compact preview in memory and load full text off the UI thread.
  - Drag-select or double-click a word in preview text and press `Cmd+C` (search keeps focus, panel stays open, copied snippet goes through normal capture; changing entries clears selection; disabled in streamer mode even during temporary reveal).
  - Image entries show a sensitive `Filename` metadata row only when capture carried a usable basename (never directories, never invented). Saved rows use background-cached thumbnails up to 96 px (falling back to original until validated); detail previews always use the original. Copy/Paste of saved images reads PNG on a worker.
  - **Favicons for web links**: Visible web links (URL entries and plain text whose trimmed content is a single `http`/`https` URL) use the Quicklinks favicon loader and shared disk cache. Sigil keeps the entry kind and stand-in label and shows the link symbol while unavailable; streamer mode hides the icon but still loads it. Showing a row can contact the site over HTTPS without opening the link (never sending path, query, or fragment), and the shared disk cache can retain the hostname even if the request fails, the entry is deleted, or incognito ends. There is no separate setting to disable favicon loading.
  - At a fixed window size, short and long entries keep identical preview bounds and metadata position (masked or not), reserving room for 4 metadata rows; overflow scrolls inside the preview and images scale to fit.
  - Actions: **Paste** (primary), **Copy**, **Delete**, **Delete All History** (Delete actions stay in the view and refresh), plus one contextual action on text/URL entries: *Encrypt for GitHub User* (plaintext) or *Decrypt Message* (armored age text), using full text without writing the clipboard early or bumping last-used time.

## Dev Tools

- **Configuration**: `[plugins.devtools]` has `enabled` plus per-tool booleans (`uuid`, `jwt`, `timestamp`, `url`, `json`, `base64`, `case`, `message`), all defaulting to `true`. Disabling a tool removes its commands. Every command carries the `dev` keyword.
- **UUID**: Generates fresh lowercase hyphenated v4 (random) or v7 (time-ordered). Enter pastes; `Cmd+Enter` copies.
- **Live inspection views** (Inspect JWT, Convert Timestamp, Inspect URL, JSON, Base64, Convert Case):
  - Accept up to **64 KiB** of multiline input. Every result has a detail pane; Copy/Paste use the exact value. On input error, primary action is `EditInput` (opens multiline editor preserving view and input).
  - Preload clipboard on open only when the user hasn't typed and text matches the tool: valid JWT, timestamp shape, URL with host, JSON starting with `{`/`[`/`"`, Base64 ≥ 4 chars decoding to clean UTF-8, or a single case-conversion line ≤ 100 bytes with a letter.
  - Inline titles use fixed stand-in labels (`UTC`, `Standard`, `Decoded header`); input rows use `key: value` titles with no subtitle; streamer mode masks titles with fixed labels only.
- **JSON**: Validates up to 64 nesting levels. Scalars show Minified JSON (preceded by Unstringified text for strings). Objects/arrays show: Formatted (2 spaces), Minified, Formatted (4 spaces), Formatted (tabs), Sorted keys (omitted if equal to 2-space), and Stringified JSON. Rows over **256 KiB** are omitted (Minified always shown). Formatting changes only whitespace outside strings, preserving numeric spelling, escapes, duplicate keys, and key order.
- **Base64**: Shows Decoded text first when nonblank input decodes to clean, nonempty UTF-8; encodes as Standard, Standard (unpadded), URL-safe, and URL-safe (unpadded).
- **JWT**: Decodes locally without verifying signatures; sections are labelled `"signature not verified"`. `exp`, `iat`, `nbf` show dates (`exp` shows expiry status); Copy uses the raw number.

### Encrypted messages (`sigil_message`)

Exposed via Dev Tools (`message`) and Clipboard History, backed by `sigil_message` (not a separate plugin):

- **Limits**: Plaintext ≤ **1 MiB**; pasted armored text ≤ **4 MiB** (Clipboard History keeps its 1 MiB text capture cap).
- **Encrypt**: Submitting plaintext fetches the GitHub user's public `login.keys` with no token, lists all supported RSA and Ed25519 keys with fingerprints (no per-key selector), and encrypts only after the user confirms the full list; copies the armored result.
- **Decrypt**: Triggered only by explicit action (`decrypt` root query with armored clipboard text, submitting pasted armor, or Clipboard History's *Decrypt Message* — never by passive selection or copying ciphertext). Submitting armored text decrypts locally without username or GitHub lookup.
- **SSH key & passphrase flow**:
  - Tries `ssh_key_paths` in order (default `["~/.ssh/id_ed25519"]`, up to 16 distinct absolute or `~/` paths; legacy single `ssh_key_path` is still accepted on read) with no extra confirmation. Never scans for other keys. A missing, unreadable, unsupported, or non-matching key does not stop later attempts; stops at the first success.
  - A stored Settings passphrase is used only when its bound digest matches the exact key file. Missing, denied, stale, or rejected stored passphrases leave that key locked. If no key succeeds, prompts for the first locked key in a masked field with a path override (wrong passphrase retries); if no key needs a passphrase, shows the editable first path with an inline error. Manual overrides try only the chosen path and never auto-save.
  - Supported passphrase-protected OpenSSH ciphers: `aes256-ctr` and `aes256-cbc` (Go `ssh`); other ciphers show an unsupported-encryption error instead of retrying. RSA and Ed25519 keys are supported.
- **Security**: Saves no messages and auto-saves no passphrases (only explicit Settings Save stores a passphrase in Keychain). Older single-key builds cannot read multiple saved passphrases; saving or removing a passphrase in an older build can overwrite the shared record. Binding preflights armor before touching keys, operates on borrowed in-process buffers (no CLI/paths/vault/policy), wipes owned secrets and failed output, and never passes secrets via args, files, env, or logs.

## Emoji

- **View**: 12-column grid with Recent (up to 24, persisted in plugin data dir) and one section per Unicode group. Queries filter by name, shortcode, and keywords (all words must match); ranking: exact name/shortcode → prefix → contains.
- **Skin tone & actions**: Setting (`default`, `light`, `medium-light`, `medium`, `medium-dark`, `dark`); item key is the toned emoji. Paste is primary; Copy and Copy Name are secondary; use records recency.
- **Root suggestions**: Up to 8 emoji for queries starting with `:` or ending with ` emoji`.

## GIF Search

- **Provider & settings**: Klipy only, behind `sigil_https` (tests use a fake provider). Settings: API key (Keychain → config → `KLIPY_API_KEY`), content filter (default `medium`), optional ISO alpha-2 locale, cache size in MiB (default **200 MB**). Without a key, shows one item copying the config snippet and makes no network calls.
- **Identity & privacy**: `customer_id` is a random UUID generated once and stored in plugin data dir. No share or report tracking calls. GIFs are not sensitive in streamer mode.
- **Search & pagination**: Empty query shows Recent (up to 50, persisted) then Trending; non-empty shows Results. Pages of 24 deduplicated by slug; selection near the end loads the next page (failed later page keeps existing sections and offers retry). Requests debounce **300 ms** on workers, drop stale replies, and cache ~50 queries in memory.
- **Downloads & cache**: Row previews fetch the smallest animated variant (≤ 6 concurrent, non-blocking); detail pane loads ≤ 1 large preview at a time. Paste/Copy download the full GIF on a worker into a size-bounded LRU cache, then emit Paste/Copy (recording Recent on success). A GIF exceeding the whole cache budget fails with a HUD. Shows `"Powered by KLIPY"` attribution.

## GitHub

- **Commands & root suggestions**: *Search Repositories* and *Pull Requests* carry the `github` keyword. `gh <terms>` and `gh pr <terms>` (case-insensitive, requiring terms) suggest one action each in root search. Repos and PRs stay out of the root catalog.
- **Settings & auth**: `token`, `orgs` (trimmed, blanks dropped, case-insensitively deduplicated keeping first spelling/order), `refresh_minutes` (5–1440, default 15). Token resolves Keychain → config, ignores `GITHUB_TOKEN`, never runs `gh`, and is sent only in `Authorization`.
- **Refresh & grouping**: Reads viewer login, then pages viewer repos and each org's repos (up to 50 pages × 100 per source, newest push first). Each repo and PR number appears in one group only: *Review Requested* → *Created by Me* → *Assigned to Me*.
- **Snapshot & concurrency**: Versioned cache snapshot holds login, fetch time, repos, and PR groups; written atomically only after all requests succeed (unreadable/incompatible snapshots ignored). On startup/reconfiguration, disk snapshots stay hidden until a refresh verifies viewer login. Opening either search shows the current results or status without scheduling a refresh; background refreshes update open views. One refresh per instance; Stop flags the instance and waits out catalog writes (workers check the flag before requests, writes, and rescheduling).
- **Error handling**:
  - No token: leaves snapshot untouched, makes no requests.
  - HTTP 401 → `Unauthorized`; HTTP 429 / GraphQL `RATE_LIMITED` / HTTP 403 with rate-limit markers → `RateLimited`; null/failed org → `OrgUnavailable` (stops refresh); other HTTP/transport/decode failures stay distinct. Partial responses accepted only when all remaining GraphQL errors are `FORBIDDEN`.
  - `Unauthorized` or failed refresh under a different login clears results and attempts snapshot removal (save/remove failures reported without private data). After viewer login is confirmed, cached rows survive ordinary warm failures under a warning only when logins match; if the first login check fails, shows error + Retry with no cached rows. Retry requests a refresh only when the scheduler is idle.
- **Display & actions**: Enter opens in browser; `Cmd+Shift+C` copies URL. Repo rows show `owner/name`, description, `Private`/`Fork` tags (opening bumps Recent, up to 50 persisted atomically). PR rows show number, title, repo, branch, latest check state, review decision, and draft status; ranking matches across all fields including displayed review/draft labels and check symbols (`✓`, `✗`, `●`).

## Letterbox

- **Purpose & idle behavior**: Shares a chosen region of a macOS display via ScreenCaptureKit into either a plain AppKit mirror window (`"Letterbox"`) or an opt-in macOS virtual display (`CGVirtualDisplay`) so meeting apps (Google Meet, Slack huddles) can share just that region. Enabled by default (`default_enabled: true`), completely idle until used: the region frame starts hidden and Screen Recording is never requested until sharing starts.
- **Commands & hotkeys**: Exposes *Start/Stop Letterbox Sharing* (`toggle_sharing`), *Show/Hide Letterbox Frame* (`toggle_frame`), and *Letterbox Frame Size* (`presets` list view with controls to start/stop sharing, show/hide frame, switch output mode, and apply the 6 presets: `1920×1080 centered`, `1280×720 centered`, `Left third`, `Middle third`, `Center half`, and `Right third`). All commands are bindable to global hotkeys.
- **Frame overlay**: Click-through transparent borderless overlay (`NSWindowSharingNone`) outlining the selected region — dashed orange (`#FF9F0A`) with output pixel size while idle, solid red (`#FF453A`) with `"● Sharing W×H"` while active. Edges move the region; corners resize it; interior clicks pass through; a compact floating pill inside the top-left offers *Start/Stop Sharing* and *Hide* buttons (excluded from capture); region clamps to display bounds (minimum 160×90 pt).
- **Capture & output sinks**: Captures the chosen `sourceRect` at 30 fps via `SCStream` excluding Sigil's own process (preventing recursive capture of both the frame overlay and Sigil's own windows) and routes `IOSurface` frames to the active sink (`SigilLetterboxSink`), caching the newest frame so switching outputs while sharing updates the new output immediately:
  - **Mirror window** (default): plain `"Letterbox"` `NSWindow` whose `CALayer` renders `IOSurface` directly so covered windows keep updating. Closing the window stops sharing.
  - **Virtual display**: creates a HiDPI `CGVirtualDisplay` (`"Letterbox"`, vendor `0x4C42`, excluded from physical display queries), unmirrors if macOS mirrors it, selects a Retina mode matching the region's even pixel size (or uses DeskPad's 15 modes when `copy_deskpad_display = true`), places a fullscreen `CALayer` window on it, and positions it touching the shared display only at its bottom-right corner. Resizing the frame updates the virtual display mode; stopping retires the display after a short settle delay.
- **Permissions & errors**: Attempts capture without pre-gating; if capture fails or remains unanswered past the 5 s watchdog while `CGPreflightScreenCaptureAccess()` is false, requests Screen Recording access once and shows an error HUD directing the user to System Settings → Privacy & Security → Screen & System Audio Recording. Virtual display creation or 10 s appearance timeout fails closed with a clear HUD error.
- **Persistence & teardown**: `[plugins.letterbox]` holds `enabled`, `output` (`mirror` default, or `virtual_display`), and `copy_deskpad_display` (`false` default). The last chosen region (`display_id`, `x`, `y`, `width`, `height`) persists atomically under `~/Library/Application Support/sigil/letterbox/region.json` (on first run defaults to `1920×1080 centered` on the widest display, tie-breaking on main). Disabling Letterbox or quitting Sigil stops capture, closes the mirror window or removes the virtual display, hides the frame, cancels the watchdog timer, and removes the Letterbox menu-bar section.

## Processes

- Lists running processes with ports and inspect/terminate actions (`scan()` returns rows; `live_check(pid)` rechecks one process before acting).
- Uses Blood with a narrow macOS `libproc` + `sysctl` binding (excluding Sigil itself, dead processes, and other users' processes).
- Checks ownership before reading arguments, never displays or copies a command line, and rechecks ownership + start time before signalling a PID so reused PIDs are never signalled by mistake.

## Quicklinks

- **Sources**: Read-only config links (`[plugins.quicklinks]`, tagged `Config`, keyed by index) and app-created links in plugin data dir both appear even with equal names.
- **Templates**: `{query}` (percent-encoded), `{argument name="x" default="..."}` (one form field per distinct name in first-appearance order; repeats share a value), `{clipboard}` (never concealed/transient/password-manager), `{date}`/`{time}`/`{datetime}` (optional `format="..."`, local time; see [Dates](search-and-privacy.md#dates)), `{uuid}` (fresh v4 per expansion), and `| raw` (unencoded). Unknown placeholders, malformed braces, or unsupported date directives fail validation (bad config links show an error item instead of vanishing; saved template text stays intact on error).
- **Root & editing**:
  - Root item opens URL (or opens a form first if `{query}` has no argument). `<keyword> <text>` / `<name> <text>` suggests the substituted link. Extra actions copy URL, edit, and delete.
  - Editing/deleting config links re-reads `config.toml`, verifies the loaded index still has the same name and URL, preserves comments/formatting/line endings, re-parses staged output, and writes atomically (a changed file aborts with a HUD).
  - Create/Edit form validates nonempty name, URL parsing as `http(s)` or any `scheme://` after sample substitution, unique space-free keyword, and optional single extended-grapheme-cluster icon. Editing never moves a link between stores; Create/Duplicate offer a "Save to" choice.
- **Manage Quicklinks**: Lists Create row first (when query empty or no matches), then saved links by ID, then config links in file order (empty sections hide). Duplicate (`Cmd+D`) prefills `"<name> copy"` with same URL/icon and no keyword. Saving from Manage shows `"Quicklink saved"` and pops; Delete requires confirmation.

## Scripts

- **Discovery**: Scans `~/.config/sigil/scripts` (only if it exists, never created) plus configured extra directories; rescans on panel show when older than **30 seconds**. Executable regular files only (following symlinks).
- **Metadata**: `@sigil.<key>` or `@raycast.<key>` comments in the first 64 lines (`@sigil` wins on conflict). Requires `title` (skipped and logged if missing). Keys: `mode`, `packageName`, `icon`, `description`, `argument1`–`argument3`, `needsConfirmation`, `currentDirectoryPath`, `refreshTime` (inline mode, minimum 10 s). Legacy `"secure": true` means password argument.
- **Arguments & execution**: `argument1`–`argument3` become inline root arguments; validates count, required values, and dropdown choices before launch; percent-encodes marked values; preserves empty optional slots in `$1`–`$3`. Runs with stdin closed in `currentDirectoryPath` (or script dir) with a **60-second timeout** (killing the whole process group) and capped output. `needsConfirmation` opens a confirmation form first.
- **Modes**:
  - `silent` / `compact`: close immediately, show last nonempty stdout line in a `SensitiveHud` on finish.
  - `fullOutput`: streams stdout/stderr into a detail view, keeping the last **256 KiB** with a truncation marker.
  - `inline`: argument-less only; shows first output line as root subtitle, refreshed while running.
  - `list`: parses JSON items into a list view (invalid JSON shows parse error + raw output).
- **Revalidation & privacy**: Manual runs revalidate file, header, and content fingerprint at activation, confirmation, and right before spawn; a change cancels the run, republishes, and shows `"Script changed — run it again"`. Inline timers revalidate before each run and stop if changed or requiring confirmation. Root item also offers *Show Script in Finder* and *Copy Path*. Any HUD containing script output uses `SensitiveHud`.

