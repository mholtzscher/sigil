#!/usr/bin/env python3
"""Emit release build-identity consts on stdout; writes nothing."""

import os
import re
import tomllib
from pathlib import Path

# Semver grammar (semver.org), ASCII digits only so no Unicode
# decimal or punctuation can reach the Blood literal or paths.
SEMVER = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?"
    r"(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$",
    re.ASCII,
)
U64_MAX = 2**64 - 1


def fail(message):
    raise SystemExit(f"release-identity: {message}")


def main():
    root = Path(__file__).resolve().parents[2]
    version = os.environ.get("SIGIL_VERSION", "")
    if not version:
        cargo = root / "shell" / "Cargo.toml"
        try:
            with cargo.open("rb") as f:
                version = tomllib.load(f)["package"]["version"]
        except (OSError, tomllib.TOMLDecodeError, KeyError, TypeError) as exc:
            fail(f"cannot read version from {cargo}: {exc}")
    match = SEMVER.fullmatch(version) if isinstance(version, str) else None
    if match is None or any(int(part) > U64_MAX for part in match.groups()[:3]):
        fail(f"invalid version: {version!r}")
    key_path = root / "shell" / "src" / "update" / "release-key.bin"
    try:
        key = key_path.read_bytes()
    except OSError as exc:
        fail(f"cannot read release key {key_path}: {exc}")
    if len(key) != 32:
        fail(f"release key must be exactly 32 bytes, got {len(key)}")
    if key == bytes(32):
        fail("release key is all zeroes")
    print("namespace sigil")
    print("priv const RELEASE_BUILD: bool = true")
    print(f'priv const BUILD_VERSION: str = "{version}"')
    print(f'priv const RELEASE_KEY_HEX: str = "{key.hex()}"')


if __name__ == "__main__":
    main()
