#!/usr/bin/env bash
set -euo pipefail
key=shell/src/update/release-key.bin
if [[ ! -f $key || $(wc -c < "$key") != 32 ]] || cmp -s -n 32 "$key" /dev/zero; then
  echo 'Invalid or empty release-key.bin: set up the release key first — see docs/releasing.md' >&2
  exit 1
fi
version=$(python3 -c 'import tomllib; print(tomllib.load(open("shell/Cargo.toml", "rb"))["package"]["version"])')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
case "$CHANNEL" in
  stable)
    [[ -s docs/releases/$version.md ]] || { echo "Missing notes for $version" >&2; exit 1; }
    if git show-ref --verify --quiet "refs/tags/v$version"; then
      echo "v$version already tagged" >&2
      exit 1
    fi
    ;;
  dev) version+="-dev.${GITHUB_RUN_NUMBER:?}" ;;
  check) ;;
  *) exit 1 ;;
esac
echo "version=$version" >> "$GITHUB_OUTPUT"
