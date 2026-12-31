#!/usr/bin/env bash
set -euo pipefail

version=$(sed -n 's/^priv const BUILD_VERSION: str = "\(.*\)"$/\1/p' app/build_identity.blood)
semver='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
[[ $version =~ $semver ]] || { echo 'Invalid BUILD_VERSION' >&2; exit 1; }
patch=${BASH_REMATCH[3]}
dev="${version%.*}.$((patch + 1))-dev.${GITHUB_RUN_NUMBER:?}"

# A queued release-please run can tag a different commit. Only build the tag
# if it points to this push, including when rerunning a failed release.
tag=v$version

builds=$(jq -cn --arg ref "$GITHUB_SHA" --arg version "$dev" \
  '[{channel:"dev", ref:$ref, version:$version}]')
if [[ $(git rev-parse --verify --quiet "refs/tags/$tag^{commit}") == "$GITHUB_SHA" ]]; then
  ref=$GITHUB_SHA
  builds=$(jq -c --arg ref "$ref" --arg version "${tag#v}" \
    '. + [{channel:"stable", ref:$ref, version:$version}]' <<< "$builds")
fi
printf 'builds=%s\n' "$builds" >> "$GITHUB_OUTPUT"
