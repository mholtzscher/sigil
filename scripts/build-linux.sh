#!/usr/bin/env bash
set -euo pipefail
cargo build --locked --release -p sigil
binary=target/release/sigil
version=$("$binary" --version)
version=${version#sigil }
mkdir -p dist
cd dist
tar -czf "sigil-$version-linux-x64.tar.gz" -C ../target/release sigil
sha256sum "sigil-$version-linux-x64.tar.gz" > SHA256SUMS
