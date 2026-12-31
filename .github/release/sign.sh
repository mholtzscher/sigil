#!/usr/bin/env bash
set -euo pipefail
umask 077

case ${CHANNEL:?} in
  dev) tag=dev ;;
  stable) tag="v$VERSION" ;;
  *) exit 1 ;;
esac
archive="sigil-$VERSION-macos-arm64.zip"
hash=$(cd dist && sha256sum "$archive")
cmp -s dist/SHA256SUMS - <<< "$hash" || { echo 'Notarized archive checksum mismatch' >&2; exit 1; }
hash=${hash%% *}
size=$(wc -c < "dist/$archive" | tr -d '[:space:]')
(( size > 0 && size <= 256 * 1024 * 1024 ))

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
printf '%s\n' "${SIGIL_UPDATE_SIGNING_KEY:?Missing SIGIL_UPDATE_SIGNING_KEY}" > "$tmp/key"
unset SIGIL_UPDATE_SIGNING_KEY
openssl pkey -in "$tmp/key" -pubout -out "$tmp/pub"
openssl pkey -pubin -in "$tmp/pub" -text -noout | grep '^ED25519 ' >/dev/null
openssl pkey -pubin -in "$tmp/pub" -outform DER | tail -c 32 > "$tmp/raw"
cmp -s "$tmp/raw" packaging/release-key.bin || {
  echo 'SIGIL_UPDATE_SIGNING_KEY does not match packaging/release-key.bin' >&2
  exit 1
}

printf 'sigil.update.v1\nmacos-arm64\n%s\n%s\n' "$VERSION" "$hash" > "$tmp/message"
openssl pkeyutl -sign -rawin -inkey "$tmp/key" -in "$tmp/message" -out "$tmp/sig"
openssl pkeyutl -verify -rawin -pubin -inkey "$tmp/pub" -in "$tmp/message" -sigfile "$tmp/sig"
signature=$(openssl base64 -A -in "$tmp/sig")
base=https://github.com/mholtzscher/sigil/releases
jq -n --arg channel "$CHANNEL" --arg version "$VERSION" \
  --arg notes "$base/tag/$tag" --arg url "$base/download/$tag/$archive" \
  --argjson size "$size" --arg sha256 "$hash" --arg signature "$signature" \
  '{schema:1, app:"sigil", channel:$channel, release:{
    version:$version, published_at:(now|todateiso8601), notes_url:$notes,
    targets: {"macos-arm64":{url:$url, size:$size, sha256:$sha256, signature:$signature}}
  }}' > "dist/$CHANNEL.json"
