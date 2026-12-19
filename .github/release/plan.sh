#!/usr/bin/env bash
set -euo pipefail
key=shell/src/update/release-key.bin
if [[ ! -f $key || $(wc -c < "$key") != 32 ]] || cmp -s -n 32 "$key" /dev/zero; then
  echo 'Invalid or empty release-key.bin: set up the release key first — see docs/releasing.md' >&2
  exit 1
fi
version=$(python3 -c 'import tomllib; print(tomllib.load(open("shell/Cargo.toml", "rb"))["package"]["version"])')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
# The action may have tagged a later merge while this push was queued.
case "$GITHUB_EVENT_NAME" in
  push)
    channel=dev
    if commit=$(git rev-parse --verify --quiet "refs/tags/v$version^{commit}") && [[ $commit == "$GITHUB_SHA" ]]; then
      channel=stable
    fi
    ;;
  workflow_dispatch)
    channel=$INPUT_CHANNEL
    [[ $channel == check || $channel == dev ]]
    ;;
  *) exit 1 ;;
esac
if [[ $channel == dev ]]; then
  patch=${version##*.}
  version="${version%.*}.$((patch + 1))-dev.${GITHUB_RUN_NUMBER:?}"
fi
echo "channel=$channel" >> "$GITHUB_OUTPUT"
echo "version=$version" >> "$GITHUB_OUTPUT"
