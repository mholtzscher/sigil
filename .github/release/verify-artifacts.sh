#!/usr/bin/env bash
set -euo pipefail
script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
[[ -f $script_dir/blood-mode.sh ]] || { echo 'Missing blood-mode.sh helper' >&2; exit 1; }
blood_macos=0
# shellcheck source=/dev/null
. "$script_dir/blood-mode.sh"
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+(-dev\.[0-9]+)?$ ]]
mkdir dist
verify() {
  local dir=$1 digest=$2 file="sigil-$VERSION-$3"
  [[ $digest =~ ^[a-f0-9]{64}$ ]]
  (
    cd "$dir"
    printf '%s  SHA256SUMS\n' "$digest" | sha256sum --check
    # Compare exact bytes; never interpret paths from a downloaded manifest.
    sha256sum "$file" | cmp - SHA256SUMS
    cp "$file" ../dist/
    cat SHA256SUMS >> ../dist/SHA256SUMS
  )
}
verify macos "$MACOS_DIGEST" macos-arm64.zip
if (( ! blood_macos )); then
  verify linux "$LINUX_DIGEST" linux-x64.tar.gz
fi
