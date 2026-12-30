#!/usr/bin/env bash
# stage-macos.sh — build and stage an ad-hoc signed Sigil.app for
# arm64 macOS. Usage:
#
#   native/scripts/stage-macos.sh [OUTPUT_DIR]
#
# OUTPUT_DIR defaults to <repo>/dist. An explicit OUTPUT_DIR must
# be absolute and new (missing or empty). Existing staged assets in
# the output dir (Sigil.app, the versioned zip, SHA256SUMS) are
# never clobbered. The build happens in a unique mktemp tree via
# prepare_build (removed on exit); only the finished bundle, zip,
# and SHA256SUMS are published. No install, notarization, publish,
# or live launch. Assets come from the verified
# native/assets/generated tree in the isolated copy. Requires
# blood 0.0.28 (PATH or $BLOOD_BIN).
set -euo pipefail

if [ "$(uname -s)" != "Darwin" ] || [ "$(uname -m)" != "arm64" ]; then
    echo "stage-macos: arm64 Darwin only" >&2
    exit 1
fi

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$script_dir/../.." && pwd)
blood_bin=${BLOOD_BIN:-blood}

out=${1:-"$repo/dist"}
case $out in
    /*) ;;
    *) echo "stage-macos: output dir must be absolute: $out" >&2; exit 1 ;;
esac
if [ -n "${1:-}" ]; then
    if [ -L "$out" ]; then
        echo "stage-macos: refusing symlink output dir: $out" >&2
        exit 1
    fi
    if [ -e "$out" ] && [ -n "$(ls -A "$out" 2>/dev/null)" ]; then
        echo "stage-macos: explicit output dir must be new: $out" >&2
        exit 1
    fi
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/sigil-stage.XXXXXX")
trap 'rm -rf "$work"' EXIT

# shellcheck disable=SC1091
. "$repo/native/scripts/prepare-build.sh"
prepare_build "$work"

export MACOSX_DEPLOYMENT_TARGET=15.0
(cd "$work/native" && "$blood_bin" --frozen build --release shell/main.blood -o "$work/sigil-bin")

home="$work/home"
mkdir -p "$home"
: > "$home/.sigil-fixture"
version_out=$(HOME="$home" "$work/sigil-bin" --version)
version=$(sed -n 's/^priv const BUILD_VERSION: str = "\(.*\)"$/\1/p' "$work/native/shell/build_identity.blood")
if [ -z "$version" ] || [ "$version_out" != "sigil $version" ]; then
    echo "stage-macos: --version output '$version_out' does not match generated BUILD_VERSION '$version'" >&2
    exit 1
fi

bundle="$work/stage/Sigil.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/assets" "$bundle/Contents/Resources/assets/lucide"
install -m 755 "$work/sigil-bin" "$bundle/Contents/MacOS/sigil"
install -m 644 "$work/native/assets/icon/sigil.icns" "$bundle/Contents/Resources/sigil.icns"
cp "$repo/native/packaging/macos/Info.plist" "$bundle/Contents/Info.plist"
plist="$bundle/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${GITHUB_RUN_NUMBER:-1}" "$plist"
cp -R "$work/native/assets/generated/." "$bundle/Contents/Resources/assets/"
# macOS uses the generated Metal shaders; drop only their WGSL counterparts.
for shader in confetti fireworks snow spell fire blood wasted rage; do
    rm -f "$bundle/Contents/Resources/assets/celebration/$shader.wgsl"
done
install -m 644 "$work/native/assets/icon/sigil.png" "$bundle/Contents/Resources/assets/sigil.png"
install -m 644 "$work/native/assets/meeting/LICENSE" "$bundle/Contents/Resources/assets/meeting/LICENSE"
install -m 644 "$work/native/assets/lucide/LICENSE" "$bundle/Contents/Resources/assets/lucide/LICENSE"
install -m 644 "$repo/native/host/NOTICE" "$bundle/Contents/Resources/NOTICE"
install -m 644 "$repo/THIRD_PARTY_NOTICES.md" "$bundle/Contents/Resources/THIRD_PARTY_NOTICES.md"

codesign --force --deep --sign - "$bundle"
codesign --verify --deep --strict "$bundle"

[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")" = "com.mholtzscher.sigil" ]
[ "$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$plist")" = "15.0" ]
[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")" = "$version" ]
minos_line=$(otool -l "$bundle/Contents/MacOS/sigil" | grep 'minos ')
[ "$minos_line" = "    minos 15.0" ]

archive="sigil-$version-macos-arm64.zip"
(cd "$work/stage" && ditto -c -k --keepParent Sigil.app "$archive" && shasum -a 256 "$archive" > SHA256SUMS)

mkdir -p "$out"
for f in Sigil.app "$archive" SHA256SUMS; do
    if [ -e "$out/$f" ] || [ -L "$out/$f" ]; then
        echo "stage-macos: refusing to clobber existing $out/$f" >&2
        exit 1
    fi
done
cp -R "$bundle" "$out/Sigil.app"
cp "$work/stage/$archive" "$work/stage/SHA256SUMS" "$out/"
echo "staged $out/Sigil.app, $out/$archive, $out/SHA256SUMS"