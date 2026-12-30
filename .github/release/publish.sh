#!/usr/bin/env bash
set -euo pipefail

export GH_REPO=${GITHUB_REPOSITORY:?}
api="repos/$GH_REPO"
archive="dist/sigil-$VERSION-macos-arm64.zip"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

case ${CHANNEL:?} in
  stable)
    tag="v$VERSION"
    [[ $(gh api "$api/commits/refs/tags/$tag" --jq '.sha') == "$RELEASE_COMMIT" ]] || {
      echo "Stable tag $tag does not match built commit $RELEASE_COMMIT" >&2
      exit 1
    }
    release=$(gh release view "$tag" --json isDraft,isPrerelease)
    jq -e '.isPrerelease == false' <<< "$release" >/dev/null
    if [[ $(jq -r '.isDraft' <<< "$release") == false ]]; then
      echo "$tag is already published; its assets will not be changed."
      exit 0
    fi
    gh release upload "$tag" --clobber "$archive" dist/SHA256SUMS dist/stable.json

    latest=true
    if current=$(gh api "$api/releases/latest" --jq '.tag_name' 2>"$tmp/error"); then
      if [[ $(printf '%s\n' "$tag" "$current" | sort -V | tail -1) != "$tag" ]]; then
        latest=false
      fi
    elif ! grep -q 'HTTP 404' "$tmp/error"; then
      cat "$tmp/error" >&2
      exit 1
    fi
    gh release edit "$tag" --draft=false --latest="$latest"
    ;;
  dev)
    if gh api "$api/releases/tags/dev" > "$tmp/release.json" 2>"$tmp/error"; then
      has_release=true
      if jq -e 'any(.assets[]; .name == "dev.json")' "$tmp/release.json" >/dev/null; then
        gh release download dev -p dev.json --dir "$tmp"
        published=$(jq -er '.release.version' "$tmp/dev.json")
        if [[ $(printf '%s\n' "$VERSION" "$published" | sort -V | tail -1) != "$VERSION" ]]; then
          echo "Skipping $VERSION: newer dev build already published ($published)."
          exit 0
        fi
      fi
    elif grep -q 'HTTP 404' "$tmp/error"; then
      has_release=false
    else
      cat "$tmp/error" >&2
      exit 1
    fi

    ref=refs/tags/dev
    refs=$(gh api "$api/git/matching-refs/tags/dev" --jq '.[].ref')
    if grep -qx "$ref" <<< "$refs"; then
      gh api --silent -X PATCH "$api/git/$ref" -f sha="$RELEASE_COMMIT" -F force=true
    else
      gh api --silent -X POST "$api/git/refs" -f ref="$ref" -f sha="$RELEASE_COMMIT"
    fi
    notes="Version $VERSION (commit $RELEASE_COMMIT)"
    if [[ $has_release == true ]]; then
      gh release edit dev --prerelease --latest=false --title 'Sigil dev' --notes "$notes"
      gh release upload dev --clobber "$archive" dist/SHA256SUMS
      gh release upload dev --clobber dist/dev.json
    else
      gh release create dev --verify-tag --prerelease --latest=false \
        --title 'Sigil dev' --notes "$notes" "$archive" dist/SHA256SUMS dist/dev.json
    fi
    assets=$(gh release view dev --json assets --jq '.assets[].name')
    while IFS= read -r asset; do
      case "$asset" in
        ''|dev.json|SHA256SUMS|"${archive##*/}") ;;
        *) gh release delete-asset dev --yes -- "$asset" ;;
      esac
    done <<< "$assets"
    ;;
  *) exit 1 ;;
esac
