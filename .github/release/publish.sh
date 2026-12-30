#!/usr/bin/env bash
set -euo pipefail
export GH_REPO=mholtzscher/sigil
api="repos/$GH_REPO"
archives=("dist/sigil-$VERSION-macos-arm64.zip" "dist/sigil-$VERSION-linux-x64.tar.gz")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
case $CHANNEL in
  stable)
    TAG="v$VERSION"
    # The tag lookup endpoint omits drafts. Inspect all pages before choosing an ID.
    gh api --paginate "$api/releases?per_page=100" |
      jq -c --arg tag "$TAG" '.[] | select(.tag_name == $tag)' > "$tmp/matches"
    count=$(wc -l < "$tmp/matches")
    if [[ $count != 1 ]]; then
      echo "Expected exactly one release for $TAG, found $count" >&2
      exit 1
    fi
    release=$(cat "$tmp/matches")
    id=$(jq -er '.id' <<< "$release")
    if ! jq -e --arg sha "$GITHUB_SHA" '.target_commitish == $sha and .prerelease == false' <<< "$release" >/dev/null ||
       [[ $(gh api "$api/commits/refs/tags/$TAG" --jq '.sha') != "$GITHUB_SHA" ]]; then
      echo "Release $id or tag $TAG does not match stable commit $GITHUB_SHA" >&2
      exit 1
    fi
    files=("${archives[@]}" dist/SHA256SUMS dist/stable.json)
    if [[ $(jq -r '.draft' <<< "$release") == false ]]; then
      # Never overwrite public assets. A retry regenerates the feed timestamp.
      for file in "${files[@]}"; do
        name=${file##*/}
        asset=$(jq -er --arg name "$name" '.assets[] | select(.name == $name) | .id' <<< "$release")
        gh api -H 'Accept: application/octet-stream' "$api/releases/assets/$asset" > "$tmp/$name"
      done
      for file in "${archives[@]}" dist/SHA256SUMS; do
        cmp "$file" "$tmp/${file##*/}"
      done
      jq -se 'map(del(.release.published_at)) | length == 2 and .[0] == .[1]' \
        dist/stable.json "$tmp/stable.json" >/dev/null
      echo "$TAG already published with matching assets."
      exit 0
    fi
    footer='**macOS:** Allow Sigil in System Settings → Privacy & Security → Accessibility to paste from Sigil the first time. If you update from an older release, macOS may ask again for Accessibility, Calendar, or Keychain access. Launch at Login may also need approval again after an update (System Settings → General → Login Items).'
    jq -r --arg footer "$footer" \
      '(.body // "") | if contains($footer) then . else . + "\n\n" + $footer end' \
      <<< "$release" > "$tmp/notes.md"
    upload=$(jq -er '.upload_url | split("{")[0]' <<< "$release")
    [[ $upload == "https://uploads.github.com/$api/releases/$id/assets" ]]
    for file in "${files[@]}"; do
      name=${file##*/}
      asset=$(jq -r --arg name "$name" '.assets[] | select(.name == $name) | .id' <<< "$release")
      if [[ -n $asset ]]; then
        gh api -X DELETE "$api/releases/assets/$asset"
      fi
      gh api -X POST -H 'Content-Type: application/octet-stream' --input "$file" "$upload?name=$name" --silent
    done

    make_latest=true
    if latest=$(gh api "$api/releases/latest" --jq '.tag_name' 2> "$tmp/error"); then
      [[ $latest =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
      if [[ $latest == "$TAG" || $(printf '%s\n' "$latest" "$TAG" | sort -V | tail -1) != "$TAG" ]]; then
        make_latest=false
        echo "::notice::Publishing $TAG without replacing latest release $latest."
      fi
    elif ! grep -q 'HTTP 404' "$tmp/error"; then
      cat "$tmp/error" >&2
      exit 1
    fi
    gh api -X PATCH "$api/releases/$id" -F draft=false -f make_latest="$make_latest" \
      -F body=@"$tmp/notes.md" --silent
    ;;
  dev)
    # Check before moving the tag. Only a missing release or feed permits a first upload.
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
