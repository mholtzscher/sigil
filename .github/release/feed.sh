#!/usr/bin/env bash
set -euo pipefail
shopt -s inherit_errexit
case ${CHANNEL:?} in
  dev) channel=dev tag=dev ;;
  stable|check) channel=stable tag="v$VERSION" ;;
  *) exit 1 ;;
esac
base=https://github.com/mholtzscher/sigil/releases
cd dist
target() {
  local file="sigil-$VERSION-$1.$2" size hash
  size=$(stat -c %s "$file")
  (( size > 0 && size <= 256 * 1024 * 1024 ))
  hash=$(sha256sum "$file")
  jq -n --arg url "$base/download/$tag/$file" --argjson size "$size" \
    --arg sha256 "${hash%% *}" --rawfile signature "../$1.sig" \
    '{url:$url, size:$size, sha256:$sha256, signature:$signature}'
}
mac=$(target macos-arm64 zip)
linux=$(target linux-x64 tar.gz)
jq -n --arg channel "$channel" --arg version "$VERSION" \
  --arg notes "$base/tag/$tag" --argjson mac "$mac" --argjson linux "$linux" \
  '{schema:1, app:"sigil", channel:$channel, release:{
    version:$version, published_at:(now|todateiso8601), notes_url:$notes,
    targets:{"macos-arm64":$mac, "linux-x64":$linux}
  }}' > "$channel.json"
