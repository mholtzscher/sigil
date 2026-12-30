#!/bin/bash
# test-seeded.sh — explicit-seed gate: discover every *_tests.blood
# with seeded tests, run each by file target with -k name filters.
# Properties --seeds 0:1000, *_model_tests --seeds 0:200; default
# engine as-is. Extracted count must equal blood's picked= count.
set -euo pipefail
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
blood_bin=${BLOOD_BIN:-blood}
"$blood_bin" --version 2>/dev/null | grep -qF 'blood 0.0.28 ' || {
  echo "test-seeded: need blood 0.0.28" >&2; exit 1; }
for d in assets/generated assets/fixtures; do
  [ -d "$repo/$d" ] || { echo "test-seeded: missing $d" >&2; exit 1; }
done
# Discover from the checkout root. Excluding .git/target/dist keeps
# VCS, build, and staging output out, so no stale copy can yield a
# duplicate path; workspace sources live in the remaining top-level
# dirs (core, shell, host, https, message, plugins).
files=$(cd "$repo" && grep -rlE '^test "[^"]+" \(seed:' --include='*_tests.blood' \
  --exclude-dir=.git --exclude-dir=target --exclude-dir=dist . | LC_ALL=C sort)
files=$(printf '%s\n' "$files" | sed 's|^\./||')
[ -n "$files" ] || { echo "test-seeded: no seeded tests found" >&2; exit 1; }
for m in core/registry_model_tests.blood shell/driver/driver_model_tests.blood \
         shell/app/registry_model_tests.blood plugins/apps/scan_model_tests.blood; do
  printf '%s\n' "$files" | grep -qxF "$m" || {
    echo "test-seeded: missing model coverage: $m" >&2; exit 1; }
done
log=$(mktemp "${TMPDIR:-/tmp}/sigil-test-seeded.XXXXXX")
trap 'rm -f "$log"' EXIT
for f in $files; do
  rel=$f
  names=$(sed -nE 's/^test "([^"]+)" \(seed:.*/\1/p' "$repo/$f")
  count=$(printf '%s\n' "$names" | grep -c .)
  [ "$count" -gt 0 ] || { echo "test-seeded: no seeded names in $rel" >&2; exit 1; }
  case $(basename "$rel" .blood) in
    *_model_tests) seeds=0:200 ;;
    *) seeds=0:1000 ;;
  esac
  timeout_s=120
  case $rel in
    plugins/clipboard/*) timeout_s=300 ;;
  esac
  kargs=()
  while IFS= read -r name; do
    [ -n "$name" ] && kargs+=(-k "$name" --timeout "$name=$timeout_s")
  done <<EOF
$names
EOF
  echo "test-seeded: $rel seeds=$seeds timeout=${timeout_s}s seeded=$count"
  cmd=("$blood_bin" test --frozen "$rel" --seeds "$seeds")
  # Native only here: fixture layout at 1,000 seeds is too slow on VM (verified native).
  case $rel in
    shell/app/overflow_properties_tests.blood) cmd+=(--engine native) ;;
  esac
  cmd+=("${kargs[@]}")
  (cd "$repo" && "${cmd[@]}") 2>&1 | tee "$log"
  picked=$(grep -oE 'picked=[0-9]+' "$log" | tail -1 | cut -d= -f2)
  [ "$picked" = "$count" ] || {
    echo "test-seeded: $rel picked=${picked:-none} seeded=$count" >&2; exit 1; }
done
echo "test-seeded: OK"