#!/usr/bin/env python3
"""Rust-free asset check and hash refresh for native/assets.

Normal check (no arguments, from repo root):
    python3 native/scripts/verify-assets.py

Maintainer update after manually editing paired files (source AND its
output counterpart together):
    python3 native/scripts/verify-assets.py --refresh
Pairs are SVG->RGBA (themes/meeting/classic map in manifest.json) and
celebration bodies/prelude->generated WGSL+Metal. --refresh refuses,
without writing manifest.json, any source-only or output-only change,
any structural break, or any extra/missing file. Directly curated
files with no counterpart (emoji.json, icon/, fixtures/, licenses)
may change alone. Release-key changes are never blessed here.
native/assets/roots.pem is checked byte-for-byte against the embedded
PEM and pinned header sha256 in native/https/roots.blood (never refreshed).
Maintaining assets needs no Rust and no generator.
"""
import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ASSETS = ROOT / "native" / "assets"
MANIFEST_PATH = ASSETS / "manifest.json"


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def inventory(base):
    return {str(p.relative_to(base)): sha(p) for p in sorted(base.rglob("*")) if p.is_file()}


def load():
    return json.loads(MANIFEST_PATH.read_text())


def inventories():
    all_files = inventory(ASSETS)
    inputs = {r: h for r, h in all_files.items()
              if not r.startswith("generated/") and r not in ("manifest.json", "roots.pem")}
    generated = {r: h for r, h in all_files.items() if r.startswith("generated/")}
    generated = {r[len("generated/"):]: h for r, h in generated.items()}
    return inputs, generated


def pairs(manifest):
    """source rel -> generated rel for every SVG->RGBA pair."""
    out = {}
    classic = manifest["classic_sources"]
    for src in (ASSETS / "themes").glob("*/*.svg"):
        rel = str(src.relative_to(ASSETS))
        theme, stem = src.parent.name, src.stem
        if theme != "classic":
            out[rel] = f"{theme}/{stem}.rgba"
    for name, base in classic.items():
        out[f"{base}.svg"] = f"classic/{name}.rgba"
    for name in manifest["meeting"]:
        out[f"meeting/{name}.svg"] = f"meeting/{name}.rgba"
    return out


def structural(manifest, inputs, generated):
    """Checks independent of manifest hashes. Returns failure strings."""
    fails = []
    gen = ASSETS / "generated"
    # Themes: canonical symbols from arcane sources; 24 per theme.
    arcane = sorted(p.stem for p in (ASSETS / "themes/arcane").glob("*.svg"))
    if len(arcane) != 24:
        fails.append(f"arcane sources: expected 24 SVGs, found {len(arcane)}")
    for theme_dir in sorted((ASSETS / "themes").iterdir()):
        if theme_dir.is_dir() and theme_dir.name != "classic":
            if sorted(p.stem for p in theme_dir.glob("*.svg")) != arcane:
                fails.append(f"themes/{theme_dir.name}: source stems differ from arcane")
    theme_names = sorted(p.name for p in (ASSETS / "themes").iterdir() if p.is_dir())
    if theme_names != sorted({r.split("/")[0] for r in generated if r.endswith(".rgba") and "/" in r} - {"meeting"}):
        fails.append("generated themes do not match source themes")
    for theme in theme_names:
        want = 36 * 36 * 4 if theme == "classic" else 56 * 56 * 4
        files = [r for r in generated if r.startswith(theme + "/") and r.count("/") == 1]
        if len(files) != 24:
            fails.append(f"generated/{theme}: expected 24 .rgba, found {len(files)}")
        for r in files:
            if (gen / r).stat().st_size != want:
                fails.append(f"generated/{r}: expected {want} bytes")
    for name in manifest["meeting"]:
        f = gen / "meeting" / f"{name}.rgba"
        if not (ASSETS / f"meeting/{name}.svg").is_file():
            fails.append(f"meeting/{name}.svg missing")
        if not f.is_file() or f.stat().st_size != 46 * 46 * 4:
            fails.append(f"generated/meeting/{name}.rgba missing or wrong size")
    for name, base in manifest["classic_sources"].items():
        if not (ASSETS / f"{base}.svg").is_file():
            fails.append(f"classic source {base}.svg for {name} missing")
    for lic in ("lucide/LICENSE", "meeting/LICENSE"):
        if lic not in inputs:
            fails.append(f"license {lic} missing")
    # emoji.json is curated data: shape only (hash pins its content).
    ep = gen / "emoji.json"
    if not ep.is_file():
        fails.append("generated/emoji.json missing")
    else:
        rows = json.loads(ep.read_text())
        variants = sum(len(r.get("variants", [])) for r in rows)
        if (len(rows), variants) != (1923, 3963):
            fails.append(f"emoji.json: expected 1923 rows/3963 variants, found {len(rows)}/{variants}")
        if any(set(r) != {"group", "shortcodes", "variants"} or not 0 <= r["group"] <= 8 for r in rows):
            fails.append("emoji.json: bad row shape or group")
    # Celebration pairs: prelude + bodies in manifest order == generated .wgsl.
    cel = manifest["celebration"]
    prelude_path = ASSETS / cel["prelude"]
    if not prelude_path.is_file():
        fails.append("celebration prelude missing")
    else:
        prelude = prelude_path.read_text()
        for eid, bodies in cel["effects"].items():
            if any(not (ASSETS / b).is_file() for b in bodies):
                fails.append(f"celebration {eid}: body missing")
                continue
            rebuilt = prelude + "".join((ASSETS / b).read_text() + "\n" for b in bodies)
            wgsl, metal = gen / "celebration" / f"{eid}.wgsl", gen / "celebration" / f"{eid}.metal"
            if not wgsl.is_file() or wgsl.read_text() != rebuilt:
                fails.append(f"celebration {eid}: generated .wgsl != prelude+bodies (stale pair)")
            if not metal.is_file():
                fails.append(f"celebration {eid}: generated .metal missing")
            elif "[[buffer(0)]]" not in metal.read_text() or any(f"[[buffer({i})]]" in metal.read_text() for i in range(1, 16)):
                fails.append(f"celebration {eid}: .metal must use only [[buffer(0)]]")
    # Roots: audited asset must byte-match embedded PEM and pinned header hash.
    roots_blood = ROOT / "native/https/roots.blood"
    roots_pem = ASSETS / "roots.pem"
    if not roots_blood.is_file() or not roots_pem.is_file():
        fails.append("roots.pem/roots.blood missing")
    else:
        blood = roots_blood.read_bytes()
        m = re.search(rb'priv const ROOTS_PEM: str = """\n(.*?)"""', blood, re.S)
        pinned = re.search(rb"native/assets/roots\.pem sha256: ([0-9a-f]{64})", blood)
        if not m or not pinned:
            fails.append("roots.blood: embedded PEM or pinned sha256 not found")
        else:
            if m.group(1) != roots_pem.read_bytes():
                fails.append("roots.pem != embedded ROOTS_PEM in native/https/roots.blood")
            if sha(roots_pem) != pinned.group(1).decode():
                fails.append("roots.pem sha256 != pinned hash in native/https/roots.blood header")
    # Release key (identity change is separate; never refreshed here).
    key_path = ROOT / "native/packaging/release-key.bin"
    key_ok = key_path.is_file() and len(key_path.read_bytes()) == 32 and key_path.read_bytes() != bytes(32) \
        and sha(key_path) == manifest["release_key_sha256"]
    if not key_ok:
        fails.append("native/packaging/release-key.bin missing, malformed, or != manifest hash")
    else:
        old = ROOT / "shell/src/update/release-key.bin"
        if old.is_file() and old.read_bytes() != key_path.read_bytes():
            fails.append("release key differs from pre-D9 shell copy")
    return fails


def set_fails(label, actual, expected):
    fails = []
    for rel in sorted(set(actual) | set(expected)):
        if rel not in expected:
            fails.append(f"{label}: unexpected file {rel}")
        elif rel not in actual:
            fails.append(f"{label}: missing file {rel}")
        elif actual[rel] != expected[rel]:
            fails.append(f"{label}: stale file {rel}")
    return fails


def main():
    args = sys.argv[1:]
    if args not in ([], ["--refresh"]):
        print(__doc__.splitlines()[3].strip(), file=sys.stderr)
        return 2
    if not MANIFEST_PATH.is_file():
        print("verify-assets: native/assets/manifest.json missing", file=sys.stderr)
        return 1
    manifest = load()
    inputs, generated = inventories()
    fails = structural(manifest, inputs, generated)
    if args == ["--refresh"]:
        fails += [f for f in set_fails("input", inputs, manifest["inputs"]) if "unexpected" in f or "missing" in f]
        fails += [f for f in set_fails("generated", generated, manifest["generated"]) if "unexpected" in f or "missing" in f]
        changed_in = {r for r in inputs if inputs.get(r) != manifest["inputs"].get(r)}
        changed_out = {r for r in generated if generated.get(r) != manifest["generated"].get(r)}
        for src, out in pairs(manifest).items():
            if (src in changed_in) != (out in changed_out):
                fails.append(f"paired change required: {src} <-> generated/{out} (edit both source and output)")
        cel = manifest["celebration"]
        for eid, bodies in cel["effects"].items():
            src_changed = cel["prelude"] in changed_in or any(b in changed_in for b in bodies)
            pair = (f"celebration/{eid}.wgsl" in changed_out, f"celebration/{eid}.metal" in changed_out)
            if src_changed and pair != (True, True):
                fails.append(f"paired change required: celebration {eid} bodies/prelude <-> generated .wgsl AND .metal")
            if not src_changed and any(pair):
                fails.append(f"paired change required: celebration {eid} output changed without source change")
        if fails:
            for f in fails:
                print(f"verify-assets: {f}", file=sys.stderr)
            print("verify-assets: refresh refused, manifest.json unchanged", file=sys.stderr)
            return 1
        changed = sorted(changed_in | {f"generated/{r}" for r in changed_out})
        if not changed:
            print("verify-assets: OK (nothing to refresh)")
            return 0
        manifest["inputs"], manifest["generated"] = inputs, generated
        MANIFEST_PATH.write_text(json.dumps(manifest, indent=1, sort_keys=True) + "\n")
        print(f"verify-assets: refreshed {len(changed)} hash(es): " + ", ".join(changed))
        return 0
    fails += set_fails("input", inputs, manifest["inputs"])
    fails += set_fails("generated", generated, manifest["generated"])
    if fails:
        for f in fails:
            print(f"verify-assets: {f}", file=sys.stderr)
        print(f"verify-assets: FAIL ({len(fails)} problems)", file=sys.stderr)
        return 1
    print("verify-assets: OK")


if __name__ == "__main__":
    sys.exit(main())