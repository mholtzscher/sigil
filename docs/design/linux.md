# Linux (paused)

Back to [Design contract](../design.md).

Linux support, CI, and packaging are currently **paused**. The rules below describe the retained Linux code for future work.

- **Window & shortcuts**: Hidden borderless transparent window; X11-native, with Wayland shortcuts via the desktop portal. If a Linux grab or portal fails, Sigil loses only the shortcut and manual launch still works.
- **Paths**: Config at `$XDG_CONFIG_HOME/sigil/config.toml`; data at `$XDG_DATA_HOME/sigil`; cache at `$XDG_CACHE_HOME/sigil`.
- **Paste & clipboard**: Paste is copy-only plus HUD (including GIF Search). `Clip.source_app` is always none.
- **Keychain**: Uses Secret Service (`libsecret`) behind the same `get`, `set`, and `delete` host operations. SSH passphrase storage is macOS-only.
- **Apps plugin**: Reads XDG `applications/` directories (earlier directories shadow later desktop IDs). Requires `Type=Application`, skips `NoDisplay` and `Hidden`, uses `Name` as title and `GenericName` as subtitle, derives keywords from `Keywords` and `Exec` basename, and keys by desktop file ID. Activation validates the desktop path, closes the panel immediately, launches on a worker via `gio launch` (fallback `gtk-launch`), and shows a HUD only if every helper fails.
- **Calendar plugin**: macOS only; Linux returns no meetings.
- **Processes plugin**: Scans via Linux `procfs` behind the same host service boundary.
- **Updates**: Switches `current` and relies on `systemd` to restart only when the service's `MainPID` matches Sigil.
