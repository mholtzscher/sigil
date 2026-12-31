#!/usr/bin/env bash
set -euo pipefail
umask 077

fail() {
  printf '%s\n' "$*" >&2
  exit 1
}

check_entitlements() {
  plutil -convert json -o - "$1" | jq -e '. == {"com.apple.security.personal-information.calendars":true}' >/dev/null || fail "$2 entitlements must be exactly calendars=true"
}

check_bundle_layout() {
  local app=$1
  [[ -x $app/Contents/MacOS/sigil ]] || fail 'Missing Sigil executable'
  [[ -z $(find "$app" ! -type f ! -type d -print) ]] || fail 'Bundle contains a symlink or special file'
  [[ -z $(find "$app/Contents/MacOS" -mindepth 1 ! -path "$app/Contents/MacOS/sigil" -print) ]] ||
    fail 'Bundle contains another executable entry point'
  [[ -z $(find "$app/Contents/Resources" -type f -perm +111 -print) ]] ||
    fail 'Bundle contains an executable resource'
}

work=$(mktemp -d)
kc=
cleanup() {
  if [[ -n $kc ]]; then
    security delete-keychain "$kc" >/dev/null 2>&1 || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
entitlements_file="$script_dir/Sigil.entitlements.plist"

[[ -n ${VERSION:-} ]] || fail 'Missing VERSION'
[[ -n ${APPLE_TEAM_ID:-} ]] || fail 'Missing APPLE_TEAM_ID'
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+(-dev\.[0-9]+)?$ ]] || fail 'Invalid VERSION syntax'
[[ $APPLE_TEAM_ID =~ ^[A-Z0-9]{10}$ ]] || fail 'Invalid APPLE_TEAM_ID syntax'

archive="sigil-$VERSION-macos-arm64.zip"
[[ -f macos/SHA256SUMS ]] || fail 'Missing macos/SHA256SUMS'
[[ -f macos/$archive ]] || fail "Missing macos/$archive"
(cd macos && shasum -a 256 "$archive" | cmp -s - SHA256SUMS) || fail 'macos/SHA256SUMS does not contain exactly the archive line'

extract="$work/extract"
mkdir -p "$extract"
ditto -x -k "macos/$archive" "$extract" || fail 'Could not extract macos archive'
app="$extract/Sigil.app"
[[ $(find "$extract" -mindepth 1 -maxdepth 1 -print) == "$app" && -d $app && ! -L $app ]] || fail 'Extracted archive must contain exactly Sigil.app'
check_bundle_layout "$app"

plist="$app/Contents/Info.plist"
bundle_id=$(plutil -extract CFBundleIdentifier raw -o - "$plist" 2>/dev/null) || fail 'Info.plist CFBundleIdentifier is missing'
[[ $bundle_id == com.mholtzscher.sigil ]] || fail 'Info.plist CFBundleIdentifier mismatch'
bundle_executable=$(plutil -extract CFBundleExecutable raw -o - "$plist" 2>/dev/null) || fail 'Info.plist CFBundleExecutable is missing'
[[ $bundle_executable == sigil ]] || fail 'Info.plist CFBundleExecutable mismatch'
bundle_version=$(plutil -extract CFBundleShortVersionString raw -o - "$plist" 2>/dev/null) || fail 'Info.plist CFBundleShortVersionString is missing'
[[ $bundle_version == "$VERSION" ]] || fail 'Info.plist CFBundleShortVersionString mismatch'
bundle_package_type=$(plutil -extract CFBundlePackageType raw -o - "$plist" 2>/dev/null) || fail 'Info.plist CFBundlePackageType is missing'
[[ $bundle_package_type == APPL ]] || fail 'Info.plist CFBundlePackageType mismatch'
min_system_version=$(plutil -extract LSMinimumSystemVersion raw -o - "$plist" 2>/dev/null) || fail 'Info.plist LSMinimumSystemVersion is missing'
[[ $min_system_version == 15.0 ]] || fail 'Info.plist LSMinimumSystemVersion mismatch'
[[ $(lipo -archs "$app/Contents/MacOS/sigil") == arm64 ]] || fail 'Bundle executable is not thin arm64'
minos_value=$(otool -l "$app/Contents/MacOS/sigil" | awk '$1 == "minos" {print $2; n++} END {if (n != 1) exit 1}') || fail 'Bundle executable must have exactly one minos load command'
[[ $minos_value == 15.0 ]] || fail 'Bundle executable minos mismatch'

check_entitlements "$entitlements_file" 'Source entitlements'
codesign --verify --strict "$app" || fail 'Existing app signature does not pass codesign --verify --strict'

# The bundle is validated; only now materialize credentials, solely in the
# temporary keychain and files removed by the EXIT trap.
[[ -n ${APPLE_CERTIFICATE_P12:-} ]] || fail 'Missing APPLE_CERTIFICATE_P12'
[[ -n ${APPLE_CERTIFICATE_PASSWORD:-} ]] || fail 'Missing APPLE_CERTIFICATE_PASSWORD'
[[ -n ${APPLE_API_KEY:-} ]] || fail 'Missing APPLE_API_KEY'
[[ -n ${APPLE_API_KEY_ID:-} ]] || fail 'Missing APPLE_API_KEY_ID'
[[ -n ${APPLE_API_ISSUER_ID:-} ]] || fail 'Missing APPLE_API_ISSUER_ID'

# codesign needs the keychain in the user search list even with --keychain.
existing_search_list=$(security list-keychains -d user) || fail 'Failed to list the user keychain search list'
kc="$work/signing.keychain-db"
search_list=("$kc")
while read -r entry; do
  [[ -n $entry ]] || continue
  [[ $entry == \"*\" ]] || fail 'Unexpected user keychain search list output'
  search_list+=("${entry:1:${#entry}-2}")
done <<< "$existing_search_list"
kc_pw=$(uuidgen)
security create-keychain -p "$kc_pw" "$kc"
security set-keychain-settings -lut 3600 "$kc"
security unlock-keychain -p "$kc_pw" "$kc"
security list-keychains -d user -s "${search_list[@]}" || fail 'Failed to add the temporary keychain to the user keychain search list'
printf '%s\n' "$APPLE_API_KEY" > "$work/api-key.p8"
printf '%s' "$APPLE_CERTIFICATE_P12" | tr -d '[:space:]' | openssl base64 -d -A > "$work/cert.p12" || fail 'Could not decode APPLE_CERTIFICATE_P12'
security import "$work/cert.p12" -k "$kc" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$kc_pw" "$kc"
unset APPLE_CERTIFICATE_P12 APPLE_CERTIFICATE_PASSWORD APPLE_API_KEY kc_pw

identity_pattern="^[[:space:]]*[0-9]+\)[[:space:]]+[0-9A-Fa-f]{40}[[:space:]]+\"Developer ID Application: .* \($APPLE_TEAM_ID\)\"\$"
matches=$(security find-identity -v -p codesigning "$kc" | grep -E "$identity_pattern" || true)
identity_count=$(printf '%s\n' "$matches" | awk 'NF{n++} END{print n+0}')
[[ $identity_count == 1 ]] || fail 'Expected exactly one Developer ID Application identity for APPLE_TEAM_ID'
identity=$(printf '%s\n' "$matches" | awk '{print $2}')

visible_identities=$(security find-identity -v -p codesigning) || fail 'Failed to list signing identities in the user keychain search list'
grep -E "^[[:space:]]*[0-9]+\)[[:space:]]+${identity}[[:space:]]" <<<"$visible_identities" >/dev/null || \
  fail 'Selected Developer ID identity not found in the user keychain search list'

codesign --force --options runtime --timestamp --entitlements "$entitlements_file" --keychain "$kc" --sign "$identity" "$app" || fail 'Failed to sign app with codesign'

ditto -c -k --keepParent "$app" "$work/submit.zip"
xcrun notarytool submit "$work/submit.zip" --wait --timeout 30m \
  --key "$work/api-key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID" \
  --output-format json > "$work/notary.json" || fail 'Notarization submission failed'
notary_status=$(jq -r '.status // "missing"' "$work/notary.json" 2>/dev/null || printf 'missing')
notary_id=$(jq -r '.id // "missing"' "$work/notary.json" 2>/dev/null || printf 'missing')
if [[ $notary_status != Accepted ]]; then
  printf 'Notarization rejected (id=%s status=%s)\n' "$notary_id" "$notary_status" >&2
  fail 'Notarization status is not Accepted'
fi
printf 'Notarization Accepted (id=%s)\n' "$notary_id"
xcrun stapler staple "$app" || fail 'Failed to staple notarization ticket'

mkdir -p macos-signed
ditto -c -k --keepParent "$app" "macos-signed/$archive"
final="$work/final"
mkdir -p "$final"
ditto -x -k "macos-signed/$archive" "$final" || fail 'Could not extract final signed archive'
final_app="$final/Sigil.app"
[[ -d $final_app ]] || fail 'Final signed archive does not contain Sigil.app'
check_bundle_layout "$final_app"
codesign --verify --strict "$final_app" || fail 'Final app does not pass codesign --verify --strict'

details=$(codesign -dvv "$final_app" 2>&1) || fail 'codesign -dvv failed for the final app'
grep -Fxq 'Identifier=com.mholtzscher.sigil' <<<"$details" || fail 'Final signature Identifier mismatch'
grep -Fxq "TeamIdentifier=$APPLE_TEAM_ID" <<<"$details" || fail 'Final signature TeamIdentifier mismatch'
grep -Eq '^CodeDirectory .*flags=0x[0-9a-fA-F]+\(([^,)]*,)*runtime(,|\))' <<<"$details" || fail 'Final signature does not have the hardened runtime flag'
authority=$(grep -F 'Authority=Developer ID Application:' <<<"$details" || true)
[[ $authority == *"($APPLE_TEAM_ID)"* ]] || fail 'Final signature is not a Developer ID Application identity for APPLE_TEAM_ID'
if ! grep -Eq '^Timestamp=.+' <<<"$details" || grep -Eq '^Timestamp=(none|not set)$' <<<"$details"; then
  fail 'Final signature has no trusted timestamp'
fi

codesign -d --entitlements - --xml "$final_app" > "$work/final-entitlements.plist" || fail 'Failed to read final app entitlements with codesign'
check_entitlements "$work/final-entitlements.plist" 'Final signature'
xcrun stapler validate "$final_app" || fail 'Final app does not pass stapler validate'
spctl --assess --type execute --verbose=4 "$final_app" || fail 'Final app does not pass spctl assessment'

(cd macos-signed && shasum -a 256 "$archive" > SHA256SUMS)
