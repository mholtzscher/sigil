#!/bin/sh
set -eu

fail() {
  echo "Sigil: $*" >&2
  exit 1
}

receipt() {
  mkdir -p "$1"
  receipt_stage=$(mktemp "$1/.install.XXXXXXXX")
  receipt_root=${2:-$root}
  escaped=$(printf '%s' "$receipt_root" | sed 's/\\/\\\\/g; s/"/\\"/g')
  printf '{"schema":1,"method":"script","root":"%s"}\n' "$escaped" > "$receipt_stage"
  mv "$receipt_stage" "$1/install.json"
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

owned_by_current_user() {
  # shellcheck disable=SC3067
  [ -O "$1" ]
}

macos_migration_eligible() {
  [ "$1" != "$2" ] &&
    [ ! -L "$3" ] && [ ! -L "$(dirname "$3")" ] && [ -f "$3" ] && owned_by_current_user "$3" &&
    [ "$(macos_recorded_root "$3" 2>/dev/null)" = "$2" ] &&
    [ ! -L "$2" ] && [ "$(macos_app_class "$2")" = ours ] && owned_by_current_user "$2" &&
    [ ! -L "$(dirname "$2")" ] && owned_by_current_user "$(dirname "$2")" &&
    [ ! -e "$1" ] && [ ! -L "$1" ] &&
    [ -d "$(dirname "$1")" ] && [ -w "$(dirname "$1")" ]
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

login_helper() {
  env -u RUNE_LOGIN_ITEM "$1/Contents/MacOS/sigil" --installer-login "$2"
}

rollback_macos() {
  # Restore the receipt even if a later move needs manual intervention.
  if [ -f "$stage/receipt.json" ] && ! cmp -s "$stage/receipt.json" "$receipt_file"; then
    receipt_stage=$(mktemp "$(dirname "$receipt_file")/.install.XXXXXXXX") &&
      cp "$stage/receipt.json" "$receipt_stage" && mv "$receipt_stage" "$receipt_file" ||
      echo "Sigil: Restore $stage/receipt.json to $receipt_file manually" >&2
  fi
  if [ -n "$dest_id" ] && [ "$(stat -f '%d:%i' "$system_root" 2>/dev/null)" = "$dest_id" ]; then
    if [ "$login_prior" = enabled ]; then
      login_helper "$system_root" disable >/dev/null ||
        echo "Sigil: Check Launch at Login for $system_root in System Settings" >&2
    fi
    mv "$system_root" "$dest_stage/shared.app" || return 1
  fi
  # Only the verified download can restore registration at the original path.
  if [ -d "$stage/new.app" ]; then
    [ ! -e "$root" ] && [ ! -L "$root" ] && mv "$stage/new.app" "$root" || return 1
  fi
  if [ "$login_prior" = enabled ]; then
    restored=$(login_helper "$root" enable) || restored=
    case "$restored" in
      enabled) ;;
      requires-approval) echo 'Sigil: Approve Launch at Login again in System Settings → General → Login Items.' >&2 ;;
      *) echo "Sigil: Could not restore Launch at Login at $root. Enable it in Sigil." >&2 ;;
    esac
  fi
  if [ -e "$root" ] || [ -L "$root" ]; then
    mv "$root" "$stage/failed.app" || return 1
  fi
  mv "$stage/previous.app" "$root" || return 1
  [ ! -f "$stage/receipt.json" ] || cmp -s "$stage/receipt.json" "$receipt_file"
}

cleanup_macos() {
  if [ "$installed" = no ] && [ -d "$stage/previous.app" ] && ! rollback_macos; then
    echo "Sigil: Rollback incomplete. Check $root and the backups in $stage ${dest_stage}" >&2
    return
  fi
  if [ -n "$dest_stage" ]; then rm -rf "$dest_stage"; fi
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
  system_root=$1
  receipt_file="$HOME/Library/Application Support/sigil/install.json"
  root=$(select_macos_root "$system_root" "$HOME/Applications/Sigil.app" "$receipt_file") || exit 1
  final_root=$root
  login_prior=
  login_now=
  dest_stage=
  dest_id=
  if macos_migration_eligible "$system_root" "$root" "$receipt_file"; then
    final_root=$system_root
  fi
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
  if [ -f "$receipt_file" ]; then cp "$receipt_file" "$stage/receipt.json"; fi
  if [ "$final_root" != "$root" ]; then
    dest_stage=$(mktemp -d "$(dirname "$system_root")/.sigil.XXXXXXXX")
  fi
  if [ -e "$root" ]; then
    quit_macos_app "$root"
    mv "$root" "$stage/previous.app"
  fi
  mv "$stage/Sigil.app" "$root" || fail 'Could not install Sigil.app'

  # Query with the verified new bundle at the old path, never the old binary.
  # Empty success is an older release without --installer-login: stay in place.
  if [ "$final_root" != "$root" ]; then
    if ! login_prior=$(login_helper "$root" status); then
      fail "Could not confirm Launch at Login for moving Sigil to $system_root; Sigil was not moved"
    fi
    case "$login_prior" in
      enabled|disabled|requires-approval) ;;
      '') final_root=$root ;;
      *) fail "Unexpected Launch at Login status for moving Sigil to $system_root; Sigil was not moved" ;;
    esac
  fi

  if [ "$final_root" != "$root" ]; then
    ditto "$root" "$dest_stage/Sigil.app"
    codesign --verify --deep --strict "$dest_stage/Sigil.app"
    dest_id=$(stat -f '%d:%i' "$dest_stage/Sigil.app")
    if [ "$login_prior" = enabled ]; then
      login_now=$(login_helper "$root" disable) && [ "$login_now" = disabled ] ||
        fail "Could not disable Launch at Login at $root"
    fi
    # Move into the parent: -n skips an occupied name without reporting an error.
    mv -n "$dest_stage/Sigil.app" "$(dirname "$system_root")/"
    [ ! -e "$dest_stage/Sigil.app" ] && [ "$(stat -f '%d:%i' "$system_root")" = "$dest_id" ] ||
      fail "Refusing to replace another app at $system_root"
    mv "$root" "$stage/new.app"
    if [ "$login_prior" = enabled ]; then
      login_now=$(login_helper "$system_root" enable) ||
        fail "Could not enable Launch at Login at $system_root"
      case "$login_now" in
        enabled|requires-approval) ;;
        *) fail "Unexpected Launch at Login status at $system_root" ;;
      esac
    fi
  fi

  receipt "$HOME/Library/Application Support/sigil" "$final_root"
  open "$final_root"
  installed=yes
  if [ "$final_root" != "$root" ]; then
    echo "Moved Sigil from $root to $final_root."
    if [ "$login_prior" != enabled ]; then
      echo 'Launch at Login stays disabled; enable it in Sigil if you want it.'
    elif [ "$login_now" = requires-approval ]; then
      echo 'Launch at Login needs approval at the new location: System Settings → General → Login Items → approve Sigil.'
    else
      echo 'Launch at Login is enabled at the new location.'
    fi
  elif [ -n "$dest_stage" ]; then
    echo "Sigil stays at $root: this version could not confirm Launch at Login, so it was not moved to $system_root."
  fi
  echo 'Search for "Launch at Login" in Sigil to enable autostart.'
  echo 'Allow Sigil in System Settings → Privacy & Security → Accessibility to paste from Sigil the first time. If you update from an older release, macOS may ask again for Accessibility, Calendar, or Keychain access. Launch at Login may also need approval again after an update (System Settings → General → Login Items).'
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
    macos-arm64) install_macos /Applications/Sigil.app ;;
    linux-x64) install_linux ;;
  esac
}

main
