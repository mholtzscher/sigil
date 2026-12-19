#!/usr/bin/env bash
set -euo pipefail
export GH_REPO=mholtzscher/sigil
api="repos/$GH_REPO"
archives=("dist/sigil-$VERSION-macos-arm64.zip" "dist/sigil-$VERSION-linux-x64.tar.gz")
case $CHANNEL in
  stable)
    # Read notes as data at the exact commit, outside the sparse checkout.
    gh api -H 'Accept: application/vnd.github.raw+json' \
      "$api/contents/docs/releases/$VERSION.md?ref=$GITHUB_SHA" > notes.md
    test -s notes.md
    gh release create "v$VERSION" --target "$GITHUB_SHA" --latest \
      --title "Sigil $VERSION" --notes-file notes.md "${archives[@]}" dist/SHA256SUMS dist/stable.json
    ;;
  dev)
    # Check before moving the tag. Only a missing release or feed permits a first upload.
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    if gh api "$api/releases/tags/dev" > "$tmp/release.json" 2> "$tmp/error"; then
      has_release=true
      has_feed=$(jq -r 'any(.assets[]; .name == "dev.json")' "$tmp/release.json")
      if [[ $has_feed == true ]]; then
        gh release download dev -p dev.json --dir "$tmp"
        published=$(jq -er '.release.version' "$tmp/dev.json")
        pattern='^[0-9]+\.[0-9]+\.[0-9]+-dev\.[0-9]+$'
        if [[ ! $published =~ $pattern || ! $VERSION =~ $pattern ]]; then
          echo 'Cannot compare invalid dev versions' >&2
          exit 1
        fi
        current_base=${published%-dev.*}
        base=${VERSION%-dev.*}
        # With equal bases only the numeric run number decides.
        if [[ $current_base == "$base" ]]; then
          current_base=${published##*.}
          base=${VERSION##*.}
        fi
        latest=$(printf '%s\n' "$base" "$current_base" | sort -V | tail -n 1)
        if [[ $base != "$latest" ]]; then
          message="Skipping $VERSION: newer dev build already published ($published)."
          echo "$message"
          echo "$message" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
          exit 0
        fi
      fi
    elif grep -q 'HTTP 404' "$tmp/error"; then
      has_release=false
    else
      cat "$tmp/error" >&2
      exit 1
    fi
    notes="Version $VERSION (commit $GITHUB_SHA)"
    refs=$(gh api "$api/git/matching-refs/tags/dev" --jq '.[].ref')
    if grep -qx refs/tags/dev <<< "$refs"; then
      gh api -X PATCH "$api/git/refs/tags/dev" -f sha="$GITHUB_SHA" -F force=true
    else
      gh api -X POST "$api/git/refs" -f ref=refs/tags/dev -f sha="$GITHUB_SHA"
    fi
    if [[ $has_release == true ]]; then
      gh release edit dev --prerelease --title 'Sigil dev' --notes "$notes"
    else
      gh release create dev --verify-tag --prerelease --title 'Sigil dev' --notes "$notes"
    fi
    gh release upload dev --clobber "${archives[@]}"
    gh release upload dev --clobber dist/SHA256SUMS
    gh release upload dev --clobber dist/dev.json
    assets=$(gh release view dev --json assets --jq '.assets[].name')
    while IFS= read -r asset; do
      case "$asset" in
        ''|dev.json|SHA256SUMS|"${archives[0]##*/}"|"${archives[1]##*/}") continue ;;
      esac
      gh release delete-asset dev --yes -- "$asset"
    done <<< "$assets"
    ;;
  *) exit 1 ;;
esac
