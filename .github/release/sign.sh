#!/usr/bin/env bash
set -euo pipefail
script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
[[ -f $script_dir/blood-mode.sh ]] || { echo 'Missing blood-mode.sh helper' >&2; exit 1; }
blood_macos=0
# shellcheck source=/dev/null
. "$script_dir/blood-mode.sh"
umask 077
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
: "${SIGIL_UPDATE_SIGNING_KEY:?Missing SIGIL_UPDATE_SIGNING_KEY; see docs/releasing.md}"
printf '%s\n' "$SIGIL_UPDATE_SIGNING_KEY" > "$tmp/key"
unset SIGIL_UPDATE_SIGNING_KEY
openssl pkey -in "$tmp/key" -pubout -out "$tmp/pub"
openssl pkey -pubin -in "$tmp/pub" -text -noout | grep '^ED25519 ' >/dev/null
openssl pkey -pubin -in "$tmp/pub" -outform DER | tail -c 32 > "$tmp/raw"
if ! cmp -s "$tmp/raw" shell/src/update/release-key.bin; then
  echo 'SIGIL_UPDATE_SIGNING_KEY does not match shell/src/update/release-key.bin; see docs/releasing.md' >&2
  exit 1
fi
cd dist
targets=(macos-arm64 linux-x64)
if (( blood_macos )); then
  targets=(macos-arm64)
fi
for target in "${targets[@]}"; do
  case $target in
    macos-arm64) ext=zip ;;
    linux-x64) ext=tar.gz ;;
  esac
  hash=$(sha256sum "sigil-$VERSION-$target.$ext")
  printf 'sigil.update.v1\n%s\n%s\n%s\n' "$target" "$VERSION" "${hash%% *}" > "$tmp/message"
  openssl pkeyutl -sign -rawin -inkey "$tmp/key" -in "$tmp/message" -out "$tmp/sig"
  openssl pkeyutl -verify -rawin -pubin -inkey "$tmp/pub" -in "$tmp/message" -sigfile "$tmp/sig"
  openssl base64 -A -in "$tmp/sig" -out "../$target.sig"
done
