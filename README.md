# Sigil

Sigil is a keyboard-driven app launcher for Apple Silicon Macs running macOS 15 or newer. Linux support is paused.

## What changed in the Blood port

The Blood port changed a few behaviors:

- **Search:** Switchblade scores text, so results can reorder. A literal substring still matches anywhere, but a fuzzy match may miss past byte 64 of a name or when the term exceeds 32 bytes.
- **HTTPS:** TLS 1.3 only. TLS 1.2-only providers, favicons, and update servers fail to connect, with no fallback.
- **Dates:** The timestamp converter and date previews use Blood's standard time functions. Dates outside roughly 1677–2262 are unavailable, `2016-12-31T23:59:60Z` becomes `2017-01-01T00:00:00Z`, and fractional seconds can lose trailing zeros.
- **Quicklinks:** Default date and time templates still work. Custom formats support only `%Y %y %m %d %e %H %M %S %N %a %A %b %B %F %T %%` plus `%z` and `%:z`. An unsupported directive such as `%Z` or `%V` shows a validation error and leaves the saved template unchanged.

## Install

The script below installs the [latest Stable release](https://github.com/mholtzscher/sigil/releases/latest). To run code that hasn't shipped yet, [build from source](#building-from-source).

```sh
curl -fsSL https://raw.githubusercontent.com/mholtzscher/sigil/main/install.sh | sh
```

The script verifies the download's size and SHA-256 checksum and installs Sigil. It starts Sigil on macOS.

- **Apple Silicon, macOS 15+ (Blood build):** `/Applications/Sigil.app` when it is writable and free, otherwise `~/Applications/Sigil.app`. Search for **Launch at Login** to start it automatically.

**Moving Sigil on macOS:** Rerun the install command to move Sigil from `~/Applications` to `/Applications`. This works when this account installed Sigil with the script, `/Applications` is writable, and no Sigil is there yet. Your settings stay, and Launch at Login is restored if it was on (macOS may ask you to approve it again). Older releases and normal updates stay where they are.

If you quit Sigil, open it from Finder or Spotlight. While it is running, use its menu-bar icon (there is no Dock icon) or your shortcut to show the launcher; **Show in Finder** reveals the running bundle. Login and update restarts start in the background.

**macOS Accessibility:** Allow Sigil in System Settings → Privacy & Security → Accessibility to paste from Sigil the first time. If you update from an older release, macOS may ask again for Accessibility, Calendar, or Keychain access. Launch at Login may also need approval again after an update (System Settings → General → Login Items).

## Updating

Pushes to `main` publish [Dev](https://github.com/mholtzscher/sigil/releases/tag/dev) after the release checks pass. A release-please merge publishes both Dev and a Stable build from the new version tag. Local builds do not publish anything.

Script installs check the selected channel (Stable by default) and verify update signatures. Select **Restart to Update Sigil** or quit to install a downloaded update. Other release builds offer a download link. Debug builds skip update checks.

Open **Settings → Updates** to see the installed version, choose **Stable** (default) or **Dev**, and turn automatic checks on or off. Changes apply immediately. Sigil only installs newer versions.

You can also edit `~/.config/sigil/config.toml`. Hand edits take effect when you next open Settings or restart Sigil. These are the defaults:

```toml
[updates]
channel = "stable" # or "dev"
check = true       # false disables automatic checks
```

**Check for Updates** still works with automatic checks off.

## Change the theme

Open **Settings → Appearance** and click a preview to apply it. To use the keyboard, press Tab to reach the gallery, browse with the arrow keys, then press Enter or Space. Sigil saves the choice with your other settings. You don't need to edit a file or restart.

**Blood** is the default theme and appears first in the gallery. It pairs red selections and monospaced result details with 24 matching relief-print icons. Upgrades preserve any theme or icon set you explicitly saved.

In the icon list, **Blood** comes right after **Match theme**. Choose a named icon set to keep it when you switch themes, or select **Match theme** to follow the theme. **Reset appearance** restores Blood and its matching icons.

## Turning off plugins

In **Settings**, open the plugin's page and turn off **Enabled**. The change takes effect immediately.

To turn off a plugin in `config.toml`, set `enabled = false` under `[plugins.<id>]` and restart Sigil.

Sigil keeps your saved data and restores your shortcuts when you turn the plugin back on.

## Join a meeting on macOS

Calendar is off by default. Open **Settings → Calendar**, turn on **Enabled**, and allow calendar access.
On macOS 14 or later, choose **Full Access**. Sigil needs this permission to read events across all accounts
synced to Apple Calendar. It never edits events. If you denied access, change it in
**System Settings → Privacy & Security → Calendars**.

While Sigil is running and the launcher is hidden, a small popup reminds you one minute
before a meeting starts. Its center lies one-third of the way down the full display
under your pointer when it opens, centered horizontally. It does not steal focus and
never asks for calendar permission.
In **Settings → Calendar**, choose **Off**, **At start**, **30 seconds**, **1 minute**, **2 minutes**,
**5 minutes**, or **10 minutes** (the default is 1 minute); or set `reminder_seconds = "60"` in
`[plugins.calendar]` in `config.toml`. An invalid value turns Calendar off until you fix it.

The popup shows one meeting at a time until the meeting ends or five minutes after it starts,
whichever comes first. Join its only link directly, or choose a provider link when there are
several. Opening the launcher hides it without dismissing the meeting; it returns when you
close the launcher if still due. Dismissing hides it for that meeting only. Streamer mode and
losing calendar access also hide it. Sigil never logs meeting links or records meeting joins.

Open Sigil to see ongoing calls first, followed by meetings starting in the next 30 minutes.
Each meeting gets one row, even when its invitation contains several call links.

Type a title or provider name (Slack Huddle, Google Meet, Microsoft Teams, or Zoom) to
filter meetings. Matching ignores case. A match on the title or on any provider keeps
the meeting and all of its call options.

Press Enter on a meeting with one call link to open that link. If a meeting has several
call links, Enter opens the Actions picker instead. Use Up/Down to choose a link and
Enter to open it. Press Escape to close the picker and return to the meeting with your
typed query preserved. Links from the same provider are numbered. Streamer mode hides
meeting rows and the picker.

## GitHub

Open **Search Repositories** to find your repositories. **Pull Requests** shows open pull requests you created, those assigned to you, and those awaiting your review. In root search, type `github` to list both commands. Use `gh <terms>` to filter repositories or `gh pr <terms>` to filter pull requests.

[Create a classic personal access token](https://github.com/settings/tokens/new) with the `repo` and `read:org` scopes. Fine-grained tokens can access only one owner. Under **Configure SSO**, authorize the token for each organization that uses SAML SSO.

Paste the token into **Settings → GitHub**. Sigil stores it in your OS keychain.

To include repositories from specific organizations, add them to the **Organizations** list in **Settings → GitHub** or set `orgs` in `config.toml`. Sigil trims each name and ignores blank and repeated names, regardless of case. If Sigil can’t read an organization because its name is misspelled or the token lacks SSO authorization, the refresh stops and shows the organization’s name, with **Retry** and **Open Settings** actions.

Sigil refreshes results in the background every 15 minutes by default. Set `refresh_minutes` in `config.toml` to change the interval (5–1440 minutes).

```toml
[plugins.github]
orgs = ["example"]
refresh_minutes = 30
```

## Building from source

Install [mise](https://mise.jdx.dev/) and Clang 16 or newer. Run `mise install --locked` in the checkout to install the same Blood 0.0.28 and Go 1.27.3 toolchains as CI. The build uses CGO for the age binding. The host uses Blood 0.0.28 `std.crypto` for SHA-256 and Ed25519 verification, so preparation builds no separate crypto library.

From the repository root, start a Bash shell with the project tools on `PATH` and build into an empty temporary directory:

```sh
mise exec -- bash
OUT=$(mktemp -d)
blood --version
. scripts/prepare-build.sh
prepare_native_deps
blood pkg fetch
git diff --exit-code -- package.lock
blood --frozen check
blood --frozen lint
blood test --frozen --engine native --all-reaching --timeout 60
blood build --frozen --release sigil.main -o "$OUT/sigil"
```

To stage a local candidate, run `scripts/stage-macos.sh "$OUT/mac"`. See [Releasing](docs/releasing.md).

### Updating assets

Standard builds use the checked-in files under `assets/generated/`. No asset generator runs at build time, and the archived Rust generator is not used. Edit paired files together, then refresh the hashes:

- **Icons:** edit the source SVG under `assets/themes/` (or `assets/meeting/`) **and** its corresponding `.rgba` under `assets/generated/` (classic sources map through `assets/manifest.json`).
- **Celebrations:** edit the shader body or prelude under `assets/celebration/` **and both** generated counterparts, `.wgsl` and `.metal`, under `assets/generated/celebration/`.
- **Curated files** have no counterpart and change alone: `assets/generated/emoji.json`, `assets/icon/`, `assets/fixtures/`, and the licenses under `assets/lucide/` and `assets/meeting/`.

Check visual changes in fixture scenes only (synthetic `HOME`, `--scene` / `--settings-fixture`), never the live app or desktop. From the repository root:

```sh
python3 scripts/verify-assets.py --refresh   # refuses unpaired source/output edits
python3 scripts/verify-assets.py             # must pass; commit the refreshed manifest.json too
```

See also [third-party notices](THIRD_PARTY_NOTICES.md).
