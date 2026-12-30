#!/usr/bin/env bash
set -euo pipefail
# Check-only planning. The default version comes from the checked-in
# Blood build identity (native/shell/build_identity.blood); there is
# no Rust-manifest version, no tag-derived stable channel, no dev channel.
# Only an explicit workflow_dispatch with INPUT_CHANNEL=check (or
# unset, which defaults to check) is accepted; push and every other
# event fail closed so no automatic build can publish or submit.
key=native/packaging/release-key.bin
if [[ ! -f $key || $(wc -c < "$key" | tr -d '[:space:]') != 32 ]] || cmp -s -n 32 "$key" /dev/zero; then
  echo 'Invalid or empty release-key.bin: set up the release key first — see docs/releasing.md' >&2
  exit 1
fi
version=$(sed -n 's/^priv const BUILD_VERSION: str = "\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)"$/\1/p' native/shell/build_identity.blood)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid BUILD_VERSION in native/shell/build_identity.blood" >&2; exit 1; }
case "$GITHUB_EVENT_NAME" in
  workflow_dispatch)
    channel=${INPUT_CHANNEL:-check}
    [[ $channel == check ]] || { echo "Only channel=check is supported (got $channel)" >&2; exit 1; }
    ;;
  *) echo "Refusing non-manual event $GITHUB_EVENT_NAME: check-only workflow_dispatch builds" >&2; exit 1 ;;
esac
echo "channel=$channel" >> "$GITHUB_OUTPUT"
echo "version=$version" >> "$GITHUB_OUTPUT"
