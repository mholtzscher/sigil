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

macos_bundle_id() {
  plutil -extract CFBundleIdentifier raw "$1/Contents/Info.plist" 2>/dev/null || true
}

macos_app_class() {
  if [ -L "$1" ]; then
    echo symlink
  elif [ ! -e "$1" ]; then
    echo absent
  elif [ -d "$1" ] && [ "$(macos_bundle_id "$1")" = com.mholtzscher.sigil ]; then
    echo ours
  else
    echo foreign
  fi
}

macos_recorded_root() {
  [ "$(plutil -extract schema raw "$1" 2>/dev/null)" = 1 ] &&
    [ "$(plutil -extract method raw "$1" 2>/dev/null)" = script ] || return 1
  recorded=$(plutil -extract root raw "$1" 2>/dev/null) || return 1
  case "$recorded" in /*) printf '%s\n' "$recorded" ;; *) return 1 ;; esac
}

# Echoes the install path: recorded root, else free writable /Applications, else
# ~/Applications. Refuses instead of replacing foreign/symlinked apps or claiming an unreceipted shared install.
select_macos_root() {
  sys=$1
  usr=$2
  receipt_file=$3
  sys_class=$(macos_app_class "$sys")
  usr_class=$(macos_app_class "$usr")
  if [ -e "$receipt_file" ] || [ -L "$receipt_file" ]; then
    if [ -L "$receipt_file" ] || ! recorded=$(macos_recorded_root "$receipt_file"); then
      fail "Invalid Sigil install receipt at $receipt_file; refusing to choose an install location"
    fi
    case "$recorded" in
      "$sys") root=$sys; other=$usr; chosen=$sys_class; neighbor=$usr_class ;;
      "$usr") root=$usr; other=$sys; chosen=$usr_class; neighbor=$sys_class ;;
      *) fail "Recorded Sigil install path is not a known location" ;;
    esac
    case "$neighbor" in
      ours|symlink) fail "Sigil also appears at $other; remove one install manually, then reinstall" ;;
    esac
    case "$chosen" in
      ours|absent) ;;
      symlink) fail "Refusing to replace the symlink at $root" ;;
      *) fail "Refusing to replace $root: it is not Sigil" ;;
    esac
  elif [ "$sys_class" = ours ]; then
    fail "Sigil is already installed at $sys without a script receipt for this user; update or remove it manually"
  elif [ "$usr_class" = ours ]; then
    root=$usr
  elif [ "$sys_class" = absent ] && [ -d "$(dirname "$sys")" ] && [ -w "$(dirname "$sys")" ]; then
    root=$sys
  else
    root=$usr
    case "$usr_class" in
      absent) ;;
      symlink) fail "Refusing to use $usr: it is a symlink" ;;
      *) fail "Refusing to use $usr: another app or file is already there" ;;
    esac
  fi
  parent=$(dirname "$root")
  [ -d "$parent" ] || { [ "$root" = "$usr" ] && mkdir -p "$parent"; } ||
    fail "Install directory $parent does not exist and cannot be created"
  [ -w "$parent" ] ||
    fail "Cannot write to $parent, so Sigil cannot be installed at $root; install or remove it manually where you can write"
  printf '%s\n' "$root"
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

# Ask only the running copy at this path to quit. Sending a quit event by
# name can launch a stopped app or target an unrelated app named Sigil.
quit_macos_app() {
  osascript -l JavaScript -e '
    ObjC.import("AppKit")
    function run(argv) {
      const running = () => $.NSRunningApplication.runningApplicationsWithBundleIdentifier("com.mholtzscher.sigil")
      const apps = running()
      if (Number(apps.count) === 0) return
      const app = apps.firstObject
      if (Number(apps.count) !== 1 || ObjC.unwrap(app.bundleURL.path) !== argv[0])
        throw Error("Another copy of Sigil is running")
      if (!app.terminate) throw Error("Quit request failed")
      for (let i = 0; i < 50 && Number(running().count); i++) delay(0.1)
      if (Number(running().count)) throw Error("Sigil is still running")
    }' "$1" || fail 'Quit Sigil manually, then reinstall.'
}

install_macos() {
  root=$(select_macos_root /Applications/Sigil.app "$HOME/Applications/Sigil.app" "$HOME/Library/Application Support/sigil/install.json") || exit 1
  parent=$(dirname "$root")
  installed=no
  stage=$(mktemp -d "$parent/.sigil.XXXXXXXX")
  trap 'cleanup_macos; rm -rf "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  ditto -x -k "$tmp/archive" "$stage"
  plist="$stage/Sigil.app/Contents/Info.plist"
  [ "$(macos_bundle_id "$stage/Sigil.app")" = com.mholtzscher.sigil ] ||
    fail 'Unexpected bundle identifier'
  [ "$(plutil -extract CFBundleExecutable raw "$plist")" = sigil ] &&
    [ -x "$stage/Sigil.app/Contents/MacOS/sigil" ] || fail 'Invalid Sigil executable'
  [ "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version" ] ||
    fail 'Unexpected bundle version'
  codesign --verify --deep --strict "$stage/Sigil.app"
  if [ -e "$root" ]; then
    quit_macos_app "$root"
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
