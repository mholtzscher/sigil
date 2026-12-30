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

# Default mode validates the original Rune bundle: exactly the 9-entry
# layout below, as in b71062e. Blood mode (SIGIL_BLOOD_MACOS=1 with
# CHANNEL=check, enforced at startup) additionally validates the
# Blood bundle against the explicit, sorted inventory in
# macos-resources.txt (paths relative to Sigil.app, "." for the root):
# any symlink, special file, executable asset, nested code, Mach-O or
# archive payload outside Contents/MacOS/sigil, missing required
# resource, or unexpected/missing/non-canonical entry fails closed.
# There are no wildcard asset allowances, and no union of the two
# layouts. The Blood comparison is NUL-delimited and type-tagged
# (d=directory, f=file), so a name containing a newline cannot spoof
# inventory entries and a file replaced by an empty directory fails.
check_bundle_layout() {
  local candidate=$1 file magic line item idx next kind expected_nul actual_nul
  local -a inv_entries=()
  [[ -d $candidate && ! -L $candidate ]] || fail 'Extracted archive must contain exactly Sigil.app'
  [[ -z $(find "$candidate" -type l -print) ]] || fail 'Bundle contains a symlink'
  [[ -z $(find "$candidate" ! -type f ! -type d -print) ]] || fail 'Bundle contains a non-regular file'
  [[ -f $candidate/Contents/MacOS/sigil && -x $candidate/Contents/MacOS/sigil ]] || fail 'Bundle Contents/MacOS/sigil is not executable'
  if [[ ${blood_macos:-0} != 1 ]]; then
    local expected_entries actual_entries
    expected_entries=$(printf '%s\n' . Contents Contents/Info.plist Contents/MacOS \
      Contents/MacOS/sigil Contents/Resources Contents/Resources/sigil.icns \
      Contents/_CodeSignature Contents/_CodeSignature/CodeResources)
    actual_entries=$(cd "$candidate" && find . -print | sed 's|^\./||' | LC_ALL=C sort)
    [[ $actual_entries == "$expected_entries" ]] || fail 'Bundle layout mismatch'
    for item in Info.plist Resources/sigil.icns _CodeSignature/CodeResources; do
      [[ -f $candidate/Contents/$item ]] || fail "Bundle Contents/$item is not a regular file"
    done
    return 0
  fi
  [[ -z $(find "$candidate" -mindepth 1 \( -name '*.app' -o -name '*.framework' -o -name '*.bundle' -o -name '*.pluginkit' -o -name '*.xctest' -o -name '*.kext' -o -name '*.plugin' -o -name '*.dylib' -o -name '*.so' -o -name '*.o' -o -name '*.a' \) -print) ]] || fail 'Bundle contains nested code'
  [[ -z $(find "$candidate" -type f ! -path "$candidate/Contents/MacOS/sigil" -perm +111 -print) ]] || fail 'Bundle contains an executable file other than Contents/MacOS/sigil'
  while IFS= read -r -d '' file; do
    [[ $file == "$candidate/Contents/MacOS/sigil" ]] && continue
    # Hex of the first 262 bytes: leading signature at chars 0-7, tar "ustar" (bytes 257-261) at chars 514-523.
    magic=$(head -c 262 "$file" | od -An -tx1 -v | tr -d '[:space:]')
    case ${magic:0:8}:${magic:514:10} in
      cffaedfe:*|feedfacf:*|cefaedfe:*|feedface:*|cafebabe:*|cafebabf:*|213c6172:*|7f454c46:*|2321*:*|504b0304:*|504b0506:*|504b0708:*|1f8b08??:*|fd377a58:*|28b52ffd:*|*:7573746172)
        fail "Bundle contains a Mach-O or archive file other than Contents/MacOS/sigil: ${file#"$candidate"/}" ;;
    esac
  done < <(find "$candidate" -type f -print0)
  [[ -f $inventory_file && ! -L $inventory_file ]] || fail 'Missing macos-resources.txt inventory'
  [[ $(tail -c 1 "$inventory_file" | od -An -tx1 | tr -d '[:space:]') == 0a ]] || fail 'Inventory must end with a newline'
  [[ $(head -n 1 "$inventory_file") == '.' ]] || fail 'Inventory must start with .'
  while IFS= read -r line || [[ -n $line ]]; do
    [[ $line =~ ^[A-Za-z0-9._/-]+$ ]] || fail "Inventory contains a non-canonical path: $line"
    case $line in
      /*|*/|*//*|*/./*|*/.|../*|*/../*|*/..)
        fail "Inventory contains a non-canonical path: $line" ;;
    esac
    inv_entries+=("$line")
  done < "$inventory_file"
  LC_ALL=C sort -c "$inventory_file" 2>/dev/null || fail 'Inventory is not sorted'
  expected_nul="$work/expected-entries.nul"
  actual_nul="$work/actual-entries.nul"
  : > "$expected_nul"
  : > "$actual_nul"
  for ((idx=0; idx<${#inv_entries[@]}; idx++)); do
    kind=f
    if [[ $idx -eq 0 ]]; then
      kind=d
    elif [[ $idx -lt $((${#inv_entries[@]} - 1)) ]]; then
      next=${inv_entries[$((idx + 1))]}
      [[ $next == "${inv_entries[idx]}"/* ]] && kind=d
    fi
    printf '%s\t%s\0' "$kind" "${inv_entries[idx]}" >> "$expected_nul"
  done
  while IFS= read -r -d '' line; do
    printf 'd\t%s\0' "${line#./}" >> "$actual_nul"
  done < <(cd "$candidate" && find . -type d -print0)
  while IFS= read -r -d '' line; do
    printf 'f\t%s\0' "${line#./}" >> "$actual_nul"
  done < <(cd "$candidate" && find . -type f -print0)
  LC_ALL=C sort -z "$expected_nul" > "$expected_nul.sorted" && mv "$expected_nul.sorted" "$expected_nul"
  LC_ALL=C sort -z "$actual_nul" > "$actual_nul.sorted" && mv "$actual_nul.sorted" "$actual_nul"
  cmp -s "$expected_nul" "$actual_nul" || fail 'Bundle layout mismatch'
  for item in Info.plist MacOS/sigil Resources/sigil.icns Resources/NOTICE Resources/THIRD_PARTY_NOTICES.md Resources/assets/emoji.json Resources/assets/sigil.png Resources/assets/lucide/LICENSE Resources/assets/meeting/LICENSE _CodeSignature/CodeResources; do
    [[ -f $candidate/Contents/$item && ! -L $candidate/Contents/$item ]] || fail "Bundle Contents/$item is not a regular file"
  done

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
[[ -f $script_dir/blood-mode.sh ]] || { echo 'Missing blood-mode.sh helper' >&2; exit 1; }
blood_macos=0
# shellcheck source=/dev/null
. "$script_dir/blood-mode.sh"
entitlements_file="$script_dir/Sigil.entitlements.plist"
inventory_file="$script_dir/macos-resources.txt"

[[ -n ${GITHUB_OUTPUT:-} ]] || fail 'Missing GITHUB_OUTPUT'
[[ -n ${VERSION:-} ]] || fail 'Missing VERSION'
[[ -n ${EXPECTED_DIGEST:-} ]] || fail 'Missing EXPECTED_DIGEST'
[[ -n ${APPLE_TEAM_ID:-} ]] || fail 'Missing APPLE_TEAM_ID'
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+(-dev\.[0-9]+)?$ ]] || fail 'Invalid VERSION syntax'
[[ $EXPECTED_DIGEST =~ ^[a-f0-9]{64}$ ]] || fail 'Invalid EXPECTED_DIGEST syntax'
[[ $APPLE_TEAM_ID =~ ^[A-Z0-9]{10}$ ]] || fail 'Invalid APPLE_TEAM_ID syntax'

archive="sigil-$VERSION-macos-arm64.zip"
[[ -f macos/SHA256SUMS ]] || fail 'Missing macos/SHA256SUMS'
manifest_digest=$(shasum -a 256 macos/SHA256SUMS | cut -d' ' -f1)
[[ $manifest_digest == "$EXPECTED_DIGEST" ]] || fail 'macos/SHA256SUMS digest mismatch'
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
if [[ $blood_macos == 1 ]]; then
  bundle_package_type=$(plutil -extract CFBundlePackageType raw -o - "$plist" 2>/dev/null) || fail 'Info.plist CFBundlePackageType is missing'
  [[ $bundle_package_type == APPL ]] || fail 'Info.plist CFBundlePackageType mismatch'
  min_system_version=$(plutil -extract LSMinimumSystemVersion raw -o - "$plist" 2>/dev/null) || fail 'Info.plist LSMinimumSystemVersion is missing'
  [[ $min_system_version == 15.0 ]] || fail 'Info.plist LSMinimumSystemVersion mismatch'
  [[ $(lipo -archs "$app/Contents/MacOS/sigil") == arm64 ]] || fail 'Bundle executable is not thin arm64'
  minos_value=$(otool -l "$app/Contents/MacOS/sigil" | awk '$1 == "minos" {print $2; n++} END {if (n != 1) exit 1}') || fail 'Bundle executable must have exactly one minos load command'
  [[ $minos_value == 15.0 ]] || fail 'Bundle executable minos mismatch'
fi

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
digest=$(shasum -a 256 macos-signed/SHA256SUMS | cut -d' ' -f1)
printf 'digest=%s\n' "$digest" >> "$GITHUB_OUTPUT"
