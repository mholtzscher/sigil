#!/usr/bin/env bash
# stage-linux.sh [absolute-output-dir] — one-file Linux x64 archive.
# Requires (all local, nothing downloaded): Linux x86_64 host, blood
# 0.0.28 ($BLOOD_BIN or PATH), clang 16+ ($WGPU_CC or clang),
# python3, binutils (nm ld objcopy ar readelf
# strings), sha256sum, tar, and WGPU_ZIP = official wgpu-native
# v29.0.1.1 Linux zip (SHA256 verified). Default output is dist/;
# an explicit dir must be absolute, is created if missing, and must
# be empty. Prior release assets are never overwritten.
set -euo pipefail
unset TAR_OPTIONS

fail() { echo "stage-linux: $*" >&2; exit 1; }

# check_version_ceiling <PREFIX_> <ceiling>: fail if readelf -V
# refs in family PREFIX_ exceed the Debian 12 max <ceiling>
# (GLIBC_2.36, GLIBCXX_3.4.30, CXXABI_1.3.13, GCC_12.0.0).
# Prints max found (empty if unreferenced).
check_version_ceiling() {
  local prefix=$1 ceiling=$2 max top grc=0
  grep -o "${prefix}[0-9.]*" "$WORK/readelf-V.txt" > "$WORK/${prefix%_}-versions.raw" || grc=$?
  [ "$grc" -le 1 ] || fail "grep ${prefix%_} versions failed rc=$grc"
  sort -Vu "$WORK/${prefix%_}-versions.raw" > "$WORK/${prefix%_}-versions.txt"
  max=$(tail -1 "$WORK/${prefix%_}-versions.txt")
  top=$(printf '%s\n%s\n' "$ceiling" "$max" | sort -V | tail -1)
  [ "$top" = "$ceiling" ] || fail "max ${prefix%_} $max exceeds Debian 12 $ceiling"
  printf '%s\n' "$max"
}

# embed_notices <bin>: add readonly non-loaded .sigil.notices
# holding headed NOTICE, THIRD_PARTY_NOTICES.md and the
# meeting/lucide asset licenses; dump must cmp equal.
embed_notices() {
  local bin=$1 rel notices=$WORK/notices.txt extracted=$WORK/notices.extracted
  local rels=(native/host/NOTICE THIRD_PARTY_NOTICES.md native/assets/meeting/LICENSE native/assets/lucide/LICENSE)
  : > "$notices"
  for rel in "${rels[@]}"; do
    [ -f "$REPO/$rel" ] || fail "notice source missing: $rel"
    { printf '===== %s =====\n' "$rel"; cat "$REPO/$rel"; printf '\n'; } >> "$notices"
  done
  objcopy --add-section ".sigil.notices=$notices" \
    --set-section-flags .sigil.notices=readonly "$bin" \
    || fail "objcopy embed_notices failed"
  objcopy --dump-section ".sigil.notices=$extracted" "$bin" \
    || fail "objcopy dump-section failed"
  cmp "$notices" "$extracted" || fail "notices section roundtrip mismatch"
}

[ "$(uname -s)" = "Linux" ] || fail "needs a Linux host (got $(uname -s))"
[ "$(uname -m)" = "x86_64" ] || fail "needs x86_64 (got $(uname -m))"

REPO=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
WGPU_SHA256=95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a

OUT=${1:-}
if [ -n "$OUT" ]; then
  case "$OUT" in
    /*) ;;
    *) fail "output dir must be absolute: $OUT" ;;
  esac
  [ ! -L "$OUT" ] || fail "output dir is a symlink: $OUT"
  if [ -e "$OUT" ]; then
    [ -d "$OUT" ] || fail "output path is not a directory: $OUT"
    [ -z "$(ls -A "$OUT")" ] || fail "output dir is not empty: $OUT"
  else
    mkdir -p "$OUT"
  fi
else
  OUT="$REPO/dist"
  mkdir -p "$OUT"
fi
[ ! -L "$OUT" ] || fail "output dir is a symlink: $OUT"
if ls "$OUT"/sigil-*-linux-x64.tar.gz >/dev/null 2>&1 \
   || [ -e "$OUT/SHA256SUMS" ] || [ -L "$OUT/SHA256SUMS" ]; then
  fail "refusing to overwrite prior release assets in $OUT"
fi

WGPU_ZIP=${WGPU_ZIP:-}
[ -n "$WGPU_ZIP" ] || fail "set WGPU_ZIP to the official v29.0.1.1 Linux zip path"
[ ! -L "$WGPU_ZIP" ] || fail "WGPU_ZIP must not be a symlink: $WGPU_ZIP"
[ -f "$WGPU_ZIP" ] || fail "WGPU_ZIP not found: $WGPU_ZIP"
for tool in python3 tar sha256sum nm ld objcopy ar readelf strings file cmp; do
  command -v "$tool" >/dev/null 2>&1 || fail "missing required tool: $tool"
done
CLANG=${WGPU_CC:-clang}
command -v "$CLANG" >/dev/null 2>&1 || fail "missing required tool: $CLANG"
actual=$(sha256sum "$WGPU_ZIP" | awk '{print $1}')
[ "$actual" = "$WGPU_SHA256" ] || fail "wgpu zip SHA256 mismatch: got $actual"

CVER=$("$CLANG" --version | sed -n '1s/.*version \([0-9][0-9]*\).*/\1/p')
[ "${CVER:-0}" -ge 16 ] || fail "need clang 16+ (Blood native compile), got: ${CVER:-unknown}"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
echo "stage-linux: work=$WORK out=$OUT clang_major=$CVER"

# shellcheck disable=SC1091
. "$REPO/native/scripts/prepare-build.sh"
prepare_build "$WORK"
find "$WORK/native/assets/generated" -type l > "$WORK/asset-symlinks.txt"
[ ! -s "$WORK/asset-symlinks.txt" ] || fail "symlinks in prepared assets: $(head -1 "$WORK/asset-symlinks.txt")"
python3 "$WORK/native/scripts/embed-assets.py" "$WORK/native/assets/generated" > "$WORK/native/shell/embedded_assets.blood"

echo "stage-linux: selective wgpu extraction (lib/libwgpu_native.a + include/ only)"
mkdir -p "$WORK/wgpu/lib" "$WORK/wgpu/include"
python3 - "$WGPU_ZIP" "$WORK/wgpu" <<'PYEOF'
import pathlib, sys, zipfile
zpath, dest = sys.argv[1], pathlib.Path(sys.argv[2])
with zipfile.ZipFile(zpath) as z:
    names = z.namelist()
    need = [n for n in names if n == "lib/libwgpu_native.a" or n.startswith("include/")]
    if "lib/libwgpu_native.a" not in need:
        sys.exit("stage-linux: lib/libwgpu_native.a missing from zip")
    if not any(n.startswith("include/webgpu/") for n in need):
        sys.exit("stage-linux: include/webgpu/ missing from zip")
    for name in need:
        info = z.getinfo(name)
        if (info.external_attr >> 16) & 0o170000 == 0o120000:
            sys.exit(f"stage-linux: symlink in zip: {name}")
        if name.endswith("/"):
            continue
        target = dest / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(z.read(name))
print("stage-linux: extracted", len(need), "entries")
PYEOF
[ -f "$WORK/wgpu/lib/libwgpu_native.a" ] || fail "libwgpu_native.a not extracted"
[ ! -e "$WORK/wgpu/lib/libwgpu_native.so" ] && [ ! -L "$WORK/wgpu/lib/libwgpu_native.so" ] \
  || fail "libwgpu_native.so must not be staged"
[ -f "$WORK/wgpu/include/webgpu/wgpu.h" ] || fail "staged webgpu/wgpu.h missing"
# Blood refuses external-package headers outside the package root
# except system paths (ui searches /usr/local/include). Require the
# verified v29 headers there, byte-identical to the extracted SDK;
# a disposable-CI helper populates it (this script never writes
# outside $WORK). No symlinks, no drift.
[ -d /usr/local/include/webgpu ] || fail "missing /usr/local/include/webgpu: populate it from the verified wgpu-native v29 SDK headers (disposable CI helper) before staging"
[ -z "$(find /usr/local/include/webgpu -type l | head -n 1)" ] || fail "symlink in /usr/local/include/webgpu"
diff -qr "$WORK/wgpu/include/webgpu" /usr/local/include/webgpu >/dev/null || fail "/usr/local/include/webgpu differs from verified extracted \$WORK/wgpu/include/webgpu (wgpu-native v29 SDK)"

echo "stage-linux: isolating wgpu C ABI (ld -r -u wgpu* + objcopy keep-global)"
cd "$WORK/wgpu/lib"
nm -g --defined-only libwgpu_native.a > nm-archive.txt
awk '$2 ~ /^[TDBRW]$/ {print $3}' nm-archive.txt | grep '^wgpu' | sort -u > wgpu-exports.txt \
  || fail "cannot enumerate wgpu exports"
NEXP=$(wc -l < wgpu-exports.txt | tr -d ' ')
[ "$NEXP" -eq 228 ] || fail "expected exactly 228 wgpu exports, got $NEXP"
echo "stage-linux: wgpu exports=$NEXP"
UARGS=()
while read -r s; do UARGS+=(-u "$s"); done < wgpu-exports.txt
ld -r "${UARGS[@]}" -o wgpu-merged.o libwgpu_native.a || fail "ld -r isolation failed (see above)"
objcopy --keep-global-symbols=wgpu-exports.txt wgpu-merged.o wgpu-abi.o || fail "objcopy isolation failed"
nm -g --defined-only wgpu-abi.o > nm-abi-globals.txt
awk '$3 !~ /^wgpu/ {print $3}' nm-abi-globals.txt > nonwgpu-globals.txt
[ ! -s nonwgpu-globals.txt ] || fail "non-wgpu globals exported: $(tr '\n' ' ' < nonwgpu-globals.txt)"
nm wgpu-abi.o > nm-abi-all.txt
grep -E ' t rust_eh_personality$' nm-abi-all.txt > /dev/null \
  || fail "local rust_eh_personality missing in isolated object"
if grep -E ' [TDBRW] rust_eh_personality$' nm-abi-all.txt > /dev/null; then
  fail "rust_eh_personality is not local in the isolated object"
fi
awk '$1 == "U" {print $2}' nm-abi-all.txt | sort -u > wgpu-undefined.txt
if grep -E '^(_ZN|_R|__rust|rust_eh)|panicking' wgpu-undefined.txt > /dev/null; then
  fail "rust-specific symbols undefined after isolation"
fi
NABI=$(awk '$2 ~ /^[TDBRW]$/ && $3 ~ /^wgpu/ {n++} END {print n+0}' nm-abi-globals.txt)
[ "$NABI" -eq 228 ] || fail "wgpu defined count $NABI != 228 exports"
ar rcs libwgpu_native.a.new wgpu-abi.o || fail "ar failed"
mv libwgpu_native.a.new libwgpu_native.a
cd "$REPO"

echo "stage-linux: frozen 0.0.28 blood build --release (cleared env, wgpu-clang wrapper)"
cp "$REPO/native/scripts/wgpu-clang" "$WORK/wgpu-clang"
chmod +x "$WORK/wgpu-clang"
BLOOD_BIN=${BLOOD_BIN:-blood}
( cd "$WORK/native" && env -i PATH="$PATH" HOME="$HOME" BLOOD_KEEP_SYMS=1 BLOOD_CC="$WORK/wgpu-clang" WGPU_CC="$CLANG" WGPU_STAGE="$WORK/wgpu" "$BLOOD_BIN" build --frozen --release sigil.main -o "$WORK/sigil" ) \
  || fail "blood build failed"
BIN="$WORK/sigil"
[ -f "$BIN" ] && [ ! -L "$BIN" ] || fail "built binary missing or a symlink: $BIN"

# Blood strips release static symbols by default; BLOOD_KEEP_SYMS=1
# kept them for this assert. Verify the defined GLOBAL DEFAULT
# wgpu C ABI symbol (numeric section index = not UND), then strip.
readelf -sW "$BIN" > "$WORK/readelf-presyms.txt"
grep -qE 'GLOBAL DEFAULT[[:space:]][[:space:]]*[0-9]+[[:space:]][[:space:]]*wgpuInstanceCreateSurface$' "$WORK/readelf-presyms.txt" || fail "wgpu C ABI not defined in binary (pre-strip)"
objcopy --strip-all "$BIN" || fail "objcopy strip-all failed"

echo "stage-linux: embedding notices into final executable (.sigil.notices, readonly non-loaded)"
embed_notices "$BIN"

echo "stage-linux: verifying binary (ELF, NEEDED, rpath, GLIBC, wgpu) from files"
file "$BIN" > "$WORK/file.txt"
grep -q "ELF 64-bit" "$WORK/file.txt" || fail "binary is not ELF64"
readelf -d "$BIN" > "$WORK/readelf-d.txt"
readelf -V "$BIN" > "$WORK/readelf-V.txt"
readelf -sW "$BIN" > "$WORK/readelf-syms.txt"
strings "$BIN" > "$WORK/strings.txt"
if grep -q "libwgpu_native\.so" "$WORK/readelf-d.txt"; then
  fail "libwgpu_native.so in NEEDED (must be statically isolated)"
fi
awk '/RUNPATH|RPATH/ {print}' "$WORK/readelf-d.txt" > "$WORK/rpath.txt"
if grep -qE "/usr/local/lib|$WORK" "$WORK/rpath.txt"; then
  fail "forbidden rpath (temp or /usr/local/lib) present"
fi
MAXGLIBC=$(check_version_ceiling GLIBC_ GLIBC_2.36)
check_version_ceiling GLIBCXX_ GLIBCXX_3.4.30 >/dev/null
check_version_ceiling CXXABI_ CXXABI_1.3.13 >/dev/null
check_version_ceiling GCC_ GCC_12.0.0 >/dev/null
if grep -q "built without the wgpu" "$WORK/strings.txt"; then
  fail "wgpu stub compiled in (staged wgpu headers not found)"
fi

echo "stage-linux: verifying exact build identity in marked temp HOME"
EXPECTED_VERSION=$(sed -n 's/^priv const BUILD_VERSION: str = "\(.*\)"$/\1/p' "$WORK/native/shell/build_identity.blood" | head -1)
[ -n "$EXPECTED_VERSION" ] || fail "BUILD_VERSION not found in generated build_identity.blood"
grep -q "RELEASE_BUILD: bool = true" "$WORK/native/shell/build_identity.blood" \
  || fail "generated identity is not a release build"
mkdir -p "$WORK/home"
: > "$WORK/home/.sigil-fixture"
# LD_BIND_NOW eagerly resolves unversioned GLib/GIO symbols (no version
# nodes to ceiling-check) against the staging host: Debian 12 in CI.
ACTUAL_VERSION=$(env -i PATH="$PATH" HOME="$WORK/home" LD_BIND_NOW=1 "$BIN" --version)
[ "$ACTUAL_VERSION" = "sigil $EXPECTED_VERSION" ] \
  || fail "version identity mismatch: got [$ACTUAL_VERSION], want [sigil $EXPECTED_VERSION]"
VERSION=$EXPECTED_VERSION

echo "stage-linux: building and inspecting tar in WORK before output"
ARCHIVE="sigil-$VERSION-linux-x64.tar.gz"
[ ! -e "$WORK/$ARCHIVE" ] || fail "work archive already exists: $WORK/$ARCHIVE"
tar -czf "$WORK/$ARCHIVE" -C "$WORK" sigil
tar -tzf "$WORK/$ARCHIVE" > "$WORK/tar-list.txt"
printf 'sigil\n' | cmp - "$WORK/tar-list.txt" || fail "archive must contain exactly sigil at root"
tar -tvzf "$WORK/$ARCHIVE" > "$WORK/tar-verbose.txt"
awk 'NR != 1 || substr($1, 1, 1) != "-" { bad = 1 } END { exit bad+0 }' "$WORK/tar-verbose.txt" \
  || fail "archive sigil entry is not a regular file"
WORK_SHA=$(sha256sum "$WORK/$ARCHIVE" | awk '{print $1}')
[ ! -e "$OUT/$ARCHIVE" ] && [ ! -L "$OUT/$ARCHIVE" ] \
  || fail "refusing to overwrite prior asset: $OUT/$ARCHIVE"
[ ! -L "$OUT/SHA256SUMS" ] || fail "refusing to overwrite symlink: $OUT/SHA256SUMS"
cp "$WORK/$ARCHIVE" "$OUT/$ARCHIVE"
cmp "$WORK/$ARCHIVE" "$OUT/$ARCHIVE" || fail "copied archive differs from inspected WORK archive"
OUT_SHA=$(sha256sum "$OUT/$ARCHIVE" | awk '{print $1}')
[ "$OUT_SHA" = "$WORK_SHA" ] || fail "output archive SHA mismatch"
( cd "$OUT" && sha256sum "$ARCHIVE" > SHA256SUMS )
echo "stage-linux: done archive=$OUT/$ARCHIVE sha256=$OUT_SHA sums=$OUT/SHA256SUMS max_glibc=${MAXGLIBC:-none}"
