#!/bin/sh
set -eu

fail() {
  echo "Sigil: $*" >&2
  exit 1
}

receipt() {
  mkdir -p "$1"
  escaped=$(printf '%s' "$root" | sed 's/\\/\\\\/g; s/"/\\"/g')
  printf '{"schema":1,"method":"script","root":"%s"}\n' "$escaped" > "$1/install.json"
}

install_linux() {
  root="$HOME/.local/share/sigil"
  unit_dir="$HOME/.config/systemd/user"
  mkdir -p "$root/versions/$version" "$HOME/.local/bin" "$unit_dir"
  tar -xzf "$tmp/archive" -C "$tmp" sigil
  stage=$(mktemp -d "$root/.install.XXXXXXXX")
  install -m 755 "$tmp/sigil" "$stage/sigil"
  mv -Tf "$stage/sigil" "$root/versions/$version/sigil"
  ln -s "versions/$version" "$stage/current"
  mv -Tf "$stage/current" "$root/current"
  rmdir "$stage"
  ln -sfnT "$root/current/sigil" "$HOME/.local/bin/sigil"
  receipt "${XDG_DATA_HOME:-$HOME/.local/share}/sigil"
  cat > "$unit_dir/sigil.service" <<'UNIT'
[Unit]
Description=Sigil
PartOf=graphical-session.target
After=graphical-session.target

[Service]
ExecStart=%h/.local/share/sigil/current/sigil
Restart=on-failure

[Install]
WantedBy=graphical-session.target
UNIT
  if [ "${SIGIL_INSTALL_NO_START:-0}" = 1 ] ||
     ! command -v systemctl >/dev/null ||
     ! systemctl --user daemon-reload; then
    echo "Start Sigil manually with: ~/.local/bin/sigil"
    return
  fi
  if ! systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|DISPLAY)=.+' >/dev/null; then
    systemctl --user enable sigil.service
    echo 'Sigil enabled. The systemd user manager has no display, so the installer skipped startup.'
    echo 'From your graphical session, run:'
    echo '  systemctl --user import-environment WAYLAND_DISPLAY DISPLAY'
    echo '  systemctl --user restart sigil.service'
    echo "Or start ~/.local/bin/sigil from your compositor's autostart."
  elif systemctl --user is-active --quiet sigil.service; then
    systemctl --user enable sigil.service
    systemctl --user restart sigil.service
    echo 'Sigil enabled and restarted.'
  else
    systemctl --user enable --now sigil.service
    echo 'Sigil enabled and started.'
  fi
}

cleanup_macos() {
  if [ -d "$stage/previous.app" ] && [ "$installed" = no ]; then
    if { [ -e "$root" ] && ! mv "$root" "$stage/failed.app"; } ||
       ! mv "$stage/previous.app" "$root"; then
      echo "Restore Sigil manually from $stage/previous.app" >&2
      return
    fi
  fi
  rm -rf "$stage"
}

install_macos() {
  root="$HOME/Applications/Sigil.app"
  mkdir -p "$HOME/Applications"
  installed=no
  stage=$(mktemp -d "$HOME/Applications/.sigil.XXXXXXXX")
  trap 'cleanup_macos; rm -rf "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  ditto -x -k "$tmp/archive" "$stage"
  plist="$stage/Sigil.app/Contents/Info.plist"
  [ "$(plutil -extract CFBundleIdentifier raw "$plist")" = com.mholtzscher.sigil ] ||
    fail 'Unexpected bundle identifier'
  [ "$(plutil -extract CFBundleExecutable raw "$plist")" = sigil ] &&
    [ -x "$stage/Sigil.app/Contents/MacOS/sigil" ] || fail 'Invalid Sigil executable'
  [ "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version" ] ||
    fail 'Unexpected bundle version'
  codesign --verify --deep --strict "$stage/Sigil.app"
  if [ -e "$root" ]; then
    osascript -e 'quit app "Sigil"' || true
    mv "$root" "$stage/previous.app"
  fi
  mv "$stage/Sigil.app" "$root" || fail 'Could not install Sigil.app'
  receipt "$HOME/Library/Application Support/sigil"
  open "$root"
  installed=yes
  echo 'Search for "Launch at Login" in Sigil to enable autostart.'
  echo 'To paste from Sigil, allow Sigil in System Settings → Privacy & Security → Accessibility. Grant access again after each update. Launch at Login may also need approval again after an update (System Settings → General → Login Items).'
}

main() {
  platform="$(uname -s)-$(uname -m)"
  case "$platform" in
    Darwin-arm64) target=macos-arm64 ;;
    Linux-x86_64) target=linux-x64 ;;
    *) fail "Unsupported $platform; requires macOS arm64 or Linux x86_64" ;;
  esac
  case "$HOME" in /*) ;; *) fail 'HOME must be absolute' ;; esac
  if printf '%s' "$HOME" | LC_ALL=C grep '[[:cntrl:]]' >/dev/null; then fail 'Invalid HOME'; fi
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  base=https://github.com/mholtzscher/sigil/releases
  feed=${SIGIL_INSTALL_FEED:-$base/latest/download/stable.json}
  curl -fsSL --proto '=https,file' --proto-redir '=https' -o "$tmp/feed" "$feed"

  # feed.sh writes one property per line. Stop at the selected object's closing brace.
  awk -v target="$target" '
    $1 == "\"version\":" { v = $2 }
    $1 == "\"" target "\":" && $2 == "{" { active = 1; next }
    active && /^ *}/ { active = 0 }
    active && $1 == "\"url\":" { url = $2 }
    active && $1 == "\"size\":" { size = $2 }
    active && $1 == "\"sha256\":" { hash = $2 }
    END { print v; print url; print size; print hash }
  ' "$tmp/feed" > "$tmp/fields"
  sed -e 's/,$//' -e 's/^"\(.*\)"$/\1/' "$tmp/fields" > "$tmp/values"
  {
    read -r version
    read -r url
    read -r size
    read -r hash
  } < "$tmp/values"
  echo "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail 'Invalid stable version'
  echo "$size" | grep -Eq '^[1-9][0-9]{0,8}$' && [ "$size" -le 268435456 ] || fail 'Invalid size'
  echo "$hash" | grep -Eq '^[0-9a-f]{64}$' || fail 'Invalid SHA-256'
  case "$url" in
    "$base/download/v$version/"*) ;;
    file://*) case "$feed" in file://*) ;; *) fail 'Unexpected local file' ;; esac ;;
    *) fail "Missing or invalid download URL for $target" ;;
  esac
  curl -fsSL --proto '=https,file' --proto-redir '=https' --max-filesize "$size" -o "$tmp/archive" "$url"
  [ "$(wc -c < "$tmp/archive")" -eq "$size" ] || fail 'Size mismatch'
  case "$target" in
    macos-arm64) actual=$(shasum -a 256 "$tmp/archive") ;;
    linux-x64) actual=$(sha256sum "$tmp/archive") ;;
  esac
  [ "${actual%% *}" = "$hash" ] || fail 'SHA-256 mismatch'
  case "$target" in
    macos-arm64) install_macos ;;
    linux-x64) install_linux ;;
  esac
}

main
