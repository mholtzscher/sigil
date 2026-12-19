#!/usr/bin/env bash
set -euo pipefail
export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --locked --release -p sigil
binary=target/release/sigil
version=$("$binary" --version)
version=${version#sigil }
bundle=dist/Sigil.app
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m 644 shell/assets/icon/sigil.icns "$bundle/Contents/Resources/sigil.icns"
install -m 755 "$binary" "$bundle/Contents/MacOS/sigil"
plist=$bundle/Contents/Info.plist
cp packaging/macos/Info.plist "$plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${GITHUB_RUN_NUMBER:-1}" "$plist"
codesign --force --deep --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
cd dist
archive="sigil-$version-macos-arm64.zip"
ditto -c -k --keepParent Sigil.app "$archive"
shasum -a 256 "$archive" > SHA256SUMS
