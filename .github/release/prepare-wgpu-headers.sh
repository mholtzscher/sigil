#!/usr/bin/env bash
# prepare-wgpu-headers.sh — CI Debian containers ONLY. Installs the
# two pinned wgpu-native v29.0.1.1 headers (wgpu.h, webgpu.h) from
# the checksum-verified $WGPU_ZIP into /usr/local/include/webgpu,
# the approved system SDK location stock Blood 0.0.28 accepts.
# Refuses: non-root, non-container hosts, a pre-existing target.
# Never chmods parent directories. Disposable containers only.
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "prepare-wgpu-headers: must run as root (CI container only)" >&2; exit 1; }
in_container=0
[ -e /.dockerenv ] || [ -e /run/.containerenv ] && in_container=1
grep -qaE 'docker|kubepods|containerd|libpod' /proc/1/cgroup 2>/dev/null && in_container=1
[ "$in_container" = 1 ] || { echo "prepare-wgpu-headers: refusing to run outside a container" >&2; exit 1; }
dest=/usr/local/include/webgpu
[ ! -e "$dest" ] && [ ! -L "$dest" ] || { echo "prepare-wgpu-headers: refusing existing target $dest" >&2; exit 1; }
zip=${WGPU_ZIP:-}
[ -n "$zip" ] && [ -f "$zip" ] || { echo "prepare-wgpu-headers: WGPU_ZIP not set or missing" >&2; exit 1; }
expected=95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a
actual=$(sha256sum "$zip" | awk '{print $1}')
[ "$actual" = "$expected" ] || { echo "prepare-wgpu-headers: wgpu zip SHA256 mismatch: got $actual" >&2; exit 1; }
mkdir -m 0755 "$dest"
python3 - "$zip" "$dest" <<'PYEOF'
import os, pathlib, sys, zipfile
zpath, dest = sys.argv[1], pathlib.Path(sys.argv[2])
allow = {"include/webgpu/wgpu.h": "wgpu.h", "include/webgpu/webgpu.h": "webgpu.h"}
with zipfile.ZipFile(zpath) as z:
    names = set(z.namelist())
    for src, dst_name in allow.items():
        if src not in names:
            sys.exit(f"prepare-wgpu-headers: pinned entry missing from zip: {src}")
        info = z.getinfo(src)
        if ((info.external_attr >> 16) & 0o170000) == 0o120000:
            sys.exit(f"prepare-wgpu-headers: symlink in zip: {src}")
        target = dest / dst_name
        target.write_bytes(z.read(src))
        os.chmod(target, 0o644)
        print("installed", target)
PYEOF
echo "prepare-wgpu-headers: done $dest"