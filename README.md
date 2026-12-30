# Sigil

Sigil is a keyboard-driven app launcher built on Rune. Search for apps and commands on macOS and Linux, with macOS as the primary platform.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/mholtzscher/sigil/main/install.sh | sh
```

The script verifies the download's size and SHA-256 checksum and installs Sigil. It starts Sigil on macOS, and on Linux when your graphical session is managed by systemd.

- **Apple Silicon, macOS 13+:** `/Applications/Sigil.app` when it is writable and free, otherwise `~/Applications/Sigil.app`. Search for **Launch at Login** to start it automatically.
- **Linux x86_64:** `~/.local/share/sigil/versions/<version>/sigil`. The `current` link selects the active version. The script links `~/.local/bin/sigil` and enables `~/.config/systemd/user/sigil.service`. If systemd lacks a display, run `systemctl --user import-environment WAYLAND_DISPLAY DISPLAY` from your graphical session, then `systemctl --user restart sigil.service`. Without systemd, add `~/.local/bin/sigil` to your compositor’s autostart.

**Moving Sigil on macOS:** Rerun the install command to move Sigil from `~/Applications` to `/Applications`. This works when this account installed Sigil with the script, `/Applications` is writable, and no Sigil is there yet. Your settings stay, and Launch at Login is restored if it was on (macOS may ask you to approve it again). Older releases and normal updates stay where they are.

If you quit Sigil, open it from Finder or Spotlight. While it is running, use its menu-bar icon (there is no Dock icon) or your shortcut to show the launcher; **Show in Finder** reveals the running bundle. Login and update restarts start in the background.

**macOS Accessibility:** Allow Sigil in System Settings → Privacy & Security → Accessibility to paste from Sigil the first time. If you update from an older release, macOS may ask again for Accessibility, Calendar, or Keychain access. Launch at Login may also need approval again after an update (System Settings → General → Login Items).

## Updating

Script installs check the selected channel (Stable by default) and verify update signatures. Select **Restart to Update Sigil** or quit to install a downloaded update. Other release builds offer a download link. Debug builds skip update checks.

Open **Settings → Updates** to see the installed version, choose **Stable** (default) or **Dev**, and turn automatic checks on or off. Changes apply immediately. Sigil only installs newer versions.

You can also edit `~/.config/sigil/config.toml`. Hand edits take effect when you next open Settings or restart Sigil. On Linux, use `$XDG_CONFIG_HOME/sigil/config.toml` if `XDG_CONFIG_HOME` is set. These are the defaults:

```toml
[updates]
channel = "stable" # or "dev"
check = true       # false disables automatic checks
```

**Check for Updates** still works with automatic checks off.

## Change the theme

Open **Settings → Appearance** and click a preview to apply it. To use the keyboard, press Tab to reach the gallery, browse with the arrow keys, then press Enter or Space. Sigil saves the choice with your other settings. You don't need to edit a file or restart.

**Arcane Minimalism** is the default, including after an upgrade. To restore the previous look, choose **Classic** and **Match theme**.

You can also choose a different icon set. Sigil keeps that choice when you switch themes until you select **Match theme**. **Reset appearance** restores Arcane Minimalism and its matching icons.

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

With rustup installed, run `cargo run -p sigil`. Rustup reads the pinned compiler and components from `rust-toolchain.toml`. On Debian or Ubuntu, install `build-essential pkg-config libxkbcommon-dev libwayland-dev libvulkan1 mesa-vulkan-drivers` first.

See [Releasing](docs/releasing.md) and [third-party notices](THIRD_PARTY_NOTICES.md).
