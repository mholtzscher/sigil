#!/usr/bin/env bash
# prepare-sodium.sh - put a static libsodium in native/host/sodium/
# (lib/libsodium.a, include/sodium.h, include/sodium/*.h) for
# native/host/package.blood to link. No arguments; run from the
# repo root (paths derive from this script, so isolated native/
# copies work too). No host installs; outputs stay under sodium/,
# which native/host/.gitignore excludes.
#
# Pin: libsodium 1.0.20 immutable release tarball (never the
# auto-updated -stable files on download.libsodium.org):
#   https://github.com/jedisct1/libsodium/releases/download/1.0.20-RELEASE/libsodium-1.0.20.tar.gz
#   SHA-256 ebb65ef6ca439333c2bb41a0c1990587288da07f6c7fd07cb3a18cc18d30ce19
# (identical bytes/hash verified against download.libsodium.org).
# On Linux, a system libsodium-dev static lib + headers are
# preferred and copied in; elsewhere the pinned source is built
# static. The marker records version+hash (or system path) plus
# host arch, so a tree copied across architectures rebuilds
# instead of reusing a wrong-arch archive.
set -euo pipefail
unset TAR_OPTIONS
[ "$#" -eq 0 ] || { echo "prepare-sodium: takes no arguments" >&2; exit 1; }

VERSION=1.0.20
URL=https://github.com/jedisct1/libsodium/releases/download/1.0.20-RELEASE/libsodium-$VERSION.tar.gz
SHA256=ebb65ef6ca439333c2bb41a0c1990587288da07f6c7fd07cb3a18cc18d30ce19
HOST_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")/../host" && pwd)
DEST=$HOST_DIR/sodium
MARKER=$DEST/.sigil-sodium-pin
ARCH="$(uname -s)-$(uname -m)"

prepared() { # $1 = wanted marker
  [ -f "$DEST/lib/libsodium.a" ] && [ -f "$DEST/include/sodium.h" ] \
    && [ -f "$MARKER" ] && [ "$(cat "$MARKER")" = "$1" ]
}

# Linux: prefer system libsodium-dev (Debian 12:
# /usr/lib/<triplet>/libsodium.a + /usr/include/sodium{,.h}).
if [ "$(uname -s)" = Linux ]; then
  for syslib in "/usr/lib/$(uname -m)-linux-gnu/libsodium.a" \
                /usr/lib/libsodium.a /usr/local/lib/libsodium.a; do
    [ -f "$syslib" ] && break || syslib=
  done
  if [ -n "$syslib" ] && [ -f /usr/include/sodium.h ] && [ -d /usr/include/sodium ]; then
    marker="system:$ARCH:$syslib"
    prepared "$marker" && { echo "prepare-sodium: already prepared ($marker)"; exit 0; }
    rm -rf "$DEST"; mkdir -p "$DEST/lib" "$DEST/include/sodium"
    cp "$syslib" "$DEST/lib/libsodium.a"
    cp /usr/include/sodium.h "$DEST/include/sodium.h"
    cp /usr/include/sodium/*.h "$DEST/include/sodium/"
    printf '%s\n' "$marker" > "$MARKER"
    echo "prepare-sodium: copied system libsodium to $DEST"
    exit 0
  fi
  echo "prepare-sodium: no system libsodium-dev found; building pinned $VERSION"
fi

marker="source:$VERSION:$SHA256:$ARCH"
prepared "$marker" && { echo "prepare-sodium: already prepared ($marker)"; exit 0; }

for tool in curl tar make; do
  command -v "$tool" >/dev/null 2>&1 || { echo "prepare-sodium: missing tool: $tool" >&2; exit 1; }
done
if command -v sha256sum >/dev/null 2>&1; then sha256_of() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then sha256_of() { shasum -a 256 "$1" | awk '{print $1}'; }
else echo "prepare-sodium: need sha256sum or shasum" >&2; exit 1; fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/sigil-sodium.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
curl -fsSL -o "$WORK/sodium.tar.gz" "$URL"
actual=$(sha256_of "$WORK/sodium.tar.gz")
[ "$actual" = "$SHA256" ] || { echo "prepare-sodium: SHA-256 mismatch: got $actual want $SHA256" >&2; exit 1; }
tar -xzf "$WORK/sodium.tar.gz" -C "$WORK"
rm -rf "$DEST"; mkdir -p "$DEST"
[ "$(uname -s)" != Darwin ] || export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-15.0}
(
  cd "$WORK/libsodium-$VERSION"
  ./configure --prefix="$DEST" --enable-static --disable-shared \
    --disable-dependency-tracking CFLAGS="${CFLAGS:--O2}"
  make -j"$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)"
  make install
)
printf '%s\n' "$marker" > "$MARKER"
echo "prepare-sodium: pinned libsodium $VERSION (static, $ARCH) in $DEST"