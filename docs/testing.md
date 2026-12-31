# Testing guide

Write plain `test` blocks in `*_tests.blood` for single examples and boundaries. Test every behavior change beyond that with native Blood seeded tests beside the code.

## Properties and models

- **Property (`test "..." (seed: u64)`)**: for a rule that holds across all inputs (decoding, validation, mapping, ranking, round trips), drawing generated values from `seed`.
- **Model (`test "..." (seed: u64, mut t: std.Tape)`)**: for stateful code with history, running generated action sequences against the real handlers and checking invariants after every step. Include stop/replace, job reordering, and failures from fakes.
  - Do not force an engine for tape/model tests: some touch host effects and refuse `--engine vm` (for example `driver state model holds`). Let `mise run sigil:test-seeded` or default engine selection pick, or verify the exact command for that test first.
- **Check the whole contract**, not one symptom. Assert facts the real code exposes; do not re-implement the logic under test to compute expected values.
- **Keep generator ranges small** so collisions and boundary conditions occur frequently (a few names, integers near limits, short lists).
- **Fake only external services** through Blood test layers: `std.sys.MemFs` or `std.r#test.TempDir` for files, `std.sys.Clock.Test` / `Env.Test` for time and config, `std.sys.Stdio.Capture` for output. Tests run offline in synthetic homes only (an empty `.sigil-fixture` marker is required for driver/fixture paths) and must never touch the network, real keychain, real processes, or real clipboard.
- **`pkg/verify` drivers**: current suites use native seeded/tape tests. Add `pkg/verify` (`verify.property`, `verify.spec`, …) only when a failure mode warrants it and the dependency is already authorized in the manifests; check `blood map --sig 'verify.*'` for exact signatures.

## Running seeded tests

> **Do not run the full `mise run sigil:test-seeded` gate locally.** It runs every property across the workspace at 1,000 seeds and every model at 200 seeds, and is reserved for the nightly CI runner (`.github/workflows/nightly.yml`).

Instead, run targeted seeded tests from the repo root for the specific properties or models you add or touch, with an explicit seed budget and no engine override:

```sh
mise exec -- blood test --frozen -k 'driver state model holds' --seeds 0:200 --timeout 'driver state model holds over generated sequences=120'
mise exec -- blood test --frozen -k 'NAME' --seeds 0:1000 --timeout 'FULL TEST NAME=120'
```

Notes on Blood test flags:
- `--seeds START:COUNT` sweeps `COUNT` seeds from `START` (without a sweep, a seeded test runs only seeds 0–7).
- With `--seed`, `--seeds`, `--fuzz`, `--replay`, or `--trace`, a bare `--timeout SEC` is refused — use `--timeout 'FULL TEST NAME=SEC'` (the full test name, not a `-k` substring; `.mise/tasks/sigil/test-seeded` uses 120s, or 300s for clipboard properties). Bare `--timeout SEC` is only for unseeded runs such as CI's `--all-reaching` smoke test.
- A skipped test, a zero-trial run, or exit 2 (no match for `-k`) is not a pass.

## Proving a property or model can fail

Before relying on a new or non-trivial property/model test, verify it actually catches bugs:

1. Copy the worktree to a scratch directory outside the repo:
   ```sh
   scratch=$(mktemp -d "${TMPDIR:-/tmp}/sigil-mutate.XXXXXX")
   rsync -a --exclude target --exclude dist ./ "$scratch/"
   ```
2. In the copy, break one line of the code under test, re-run `prepare_native_deps` there if the test links native dependencies, and run the same seeded command from the copy root.
3. Read the minimized counterexample, then replay it once:
   - `bt1_…` token: `blood test --replay bt1_…` (the token alone — no targets or `-k`; add `--trace` to inspect one case).
   - Plain seeded case: `blood test --frozen --exact -k 'FULL TEST NAME' --seed N --timeout 'FULL TEST NAME=120'` (`--exact` requires the full test name).
4. Delete the scratch copy. Never plant a bug in the shared worktree.

If a test fails on unmodified code, you may have found a real bug. Replay the token or seed to confirm, keep the test, and report the counterexample, exact test name, seed or `bt1_` token, engine, and replay command. Do not weaken the test to make it pass.
