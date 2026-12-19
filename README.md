# Sigil

Sigil is a keyboard-driven app launcher built on Rune. Search for apps and commands on macOS and Linux, with macOS as the primary platform.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/mholtzscher/sigil/main/install.sh | sh
```

The script verifies the download's size and SHA-256 checksum and installs Sigil for your account. It starts Sigil on macOS, and on Linux when your graphical session is managed by systemd.

- **Apple Silicon, macOS 13+:** `~/Applications/Sigil.app`. Search for **Launch at Login** to start it automatically.
- **Linux x86_64:** `~/.local/share/sigil/versions/<version>/sigil`. The `current` link selects the active version. The script links `~/.local/bin/sigil` and enables `~/.config/systemd/user/sigil.service`. If systemd lacks a display, run `systemctl --user import-environment WAYLAND_DISPLAY DISPLAY` from your graphical session, then `systemctl --user restart sigil.service`. Without systemd, add `~/.local/bin/sigil` to your compositor’s autostart.

**macOS Accessibility:** To paste from Sigil, allow Sigil in System Settings → Privacy & Security → Accessibility. Grant access again after each update. Launch at Login may also need approval again after an update (System Settings → General → Login Items).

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

## Turning off plugins

In **Settings**, open the plugin's page and turn off **Enabled**. The change takes effect immediately.

To turn off a plugin in `config.toml`, set `enabled = false` under `[plugins.<id>]` and restart Sigil.

Sigil keeps your saved data and restores your shortcuts when you turn the plugin back on.

## Building from source

With rustup installed, run `cargo run -p sigil`. Rustup reads the pinned compiler and components from `rust-toolchain.toml`. On Debian or Ubuntu, install `build-essential pkg-config libxkbcommon-dev libwayland-dev libvulkan1 mesa-vulkan-drivers` first.

See [Releasing](docs/releasing.md) and [third-party notices](THIRD_PARTY_NOTICES.md).
