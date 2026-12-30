#!/usr/bin/env bash
# prepare-build.sh — sourced; do not execute.
#
#   . scripts/prepare-build.sh
#   prepare_native_deps        # no args, at the checkout root
#   prepare_build "$WORK"      # WORK: absolute, existing, empty dir
#
# prepare_native_deps: require blood 0.0.28, verify assets, let
# prepare-sodium.sh validate/build the pinned libsodium, and
# freshly build the Go age archive. prepare_build does the same
# inside an isolated copy of the workspace under WORK/src (release
# identity generated there; sodium/age never copied from the checkout).
# Bash 3.2 compatible; functions return non-zero on failure.

_sigil_root() {
    local dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd) || return 1
    cd "$dir/.." && pwd
}

_sigil_require_blood_028() {
    local blood_bin=${BLOOD_BIN:-blood} version
    version=$("$blood_bin" --version 2>/dev/null) || {
        echo "prepare-build: cannot run blood: $blood_bin" >&2; return 1
    }
    # shellcheck disable=SC2086 # word splitting of --version output is intended
    set -- $version
    [ "${2:-}" = "0.0.28" ] || {
        echo "prepare-build: need blood 0.0.28, got: $version" >&2; return 1
    }
}

# Fresh Go age build into <srcroot>/message/libsigil_age.a (+.h),
# which message/package.blood links from ".".
_sigil_build_age() {
    local srcroot=$1
    command -v go >/dev/null 2>&1 || {
        echo "prepare-build: missing required tool: go" >&2; return 1
    }
    if [ "$(uname -s)" = "Darwin" ]; then
        # Go ignores MACOSX_DEPLOYMENT_TARGET (its objects default to
        # the host OS), so pass the floor explicitly; the flags also
        # key the Go build cache to this deployment target.
        export MACOSX_DEPLOYMENT_TARGET=15.0
        CGO_CFLAGS="${CGO_CFLAGS:-} -mmacosx-version-min=15.0"
        CGO_LDFLAGS="${CGO_LDFLAGS:-} -mmacosx-version-min=15.0"
        export CGO_CFLAGS CGO_LDFLAGS
    fi
    ( cd "$srcroot/message/age" && CGO_ENABLED=1 go build -mod=readonly -trimpath -buildmode=c-archive -o ../libsigil_age.a . ) || return 1
    [ -s "$srcroot/message/libsigil_age.a" ] && [ -s "$srcroot/message/libsigil_age.h" ] || {
        echo "prepare-build: age archive/header missing after go build under $srcroot/message" >&2; return 1
    }
}

prepare_native_deps() {
    local repo
    repo=$(_sigil_root) || return 1
    _sigil_require_blood_028 || return 1
    python3 "$repo/scripts/verify-assets.py" || return 1
    bash "$repo/scripts/prepare-sodium.sh" || return 1
    _sigil_build_age "$repo" || return 1
    if [ "$(uname -s)" = "Linux" ] && [ ! -f /usr/include/libsecret-1/libsecret/secret.h ] \
        && ! pkg-config --exists libsecret-1 2>/dev/null; then
        echo "prepare-build: missing libsecret-1 headers (Debian: libsecret-1-dev)" >&2; return 1
    fi
}

prepare_build() {
    local work=${1:-} repo
    case $work in
        /*) ;;
        *) echo "prepare_build: WORK must be an absolute path: $work" >&2; return 1 ;;
    esac
    work=${work%/}
    [ -d "$work" ] || { echo "prepare_build: WORK does not exist: $work" >&2; return 1; }
    [ -z "$(ls -A "$work" 2>/dev/null)" ] || { echo "prepare_build: WORK is not empty: $work" >&2; return 1; }
    repo=$(_sigil_root) || return 1
    _sigil_require_blood_028 || return 1
    if [ "$(uname -s)" = "Darwin" ]; then
        export MACOSX_DEPLOYMENT_TARGET=15.0
    fi
    # Isolated workspace copy under $work/src. Explicit top-level
    # list only: never .git, docs/specs, dist/staging output, or
    # the generated sodium tree / age archive (rebuilt below).
    # assets/generated is checked-in prebuilt data and stays.
    local src="$work/src"
    mkdir -p "$src" || return 1
    tar -cf "$work/.src-copy.tar" -C "$repo" \
        --exclude 'host/sodium' --exclude 'host/sodium/*' \
        --exclude 'message/libsigil_age.a' --exclude 'message/libsigil_age.h' \
        --exclude 'target' --exclude '*/target' \
        app assets core host https message packaging plugins shell scripts \
        package.blood package.lock workspace.blood || return 1
    tar -xf "$work/.src-copy.tar" -C "$src" || return 1
    rm -f "$work/.src-copy.tar" || return 1
    # Belt and braces if a tar variant ignores an exclude above:
    # sodium and the age archive are rebuilt in WORK, never
    # reused from the checkout.
    rm -f "$src/message/libsigil_age.a" "$src/message/libsigil_age.h" || return 1
    rm -rf "$src/host/sodium" || return 1
    [ -z "$(find "$src/assets/generated" -type l 2>/dev/null | head -n 1)" ] || {
        echo "prepare_build: symlink in prepared assets" >&2; return 1
    }
    python3 "$src/scripts/verify-assets.py" || return 1
    # Via temp: release-identity.py reads the dev const it replaces.
    python3 "$src/scripts/release-identity.py" > "$work/.build_identity.blood" || return 1
    mv "$work/.build_identity.blood" "$src/app/build_identity.blood" || return 1
    bash "$src/scripts/prepare-sodium.sh" || return 1
    _sigil_build_age "$src" || return 1
}
