# Testing guide

Back to [Docs](../README.md).

Write plain `test` blocks in `*_tests.blood` for single examples and boundaries. Test every behavior change beyond that with native Blood seeded tests beside the code.

## Writing properties and models

- **Property (`test "..." (seed: u64)`)**: For rules that hold across all inputs (decoding, validation, mapping, ranking, round trips), drawing generated values from `seed`.
- **Model (`test "..." (seed: u64, mut t: std.Tape)`)**: For stateful code with history, running generated action sequences against real handlers and checking invariants after every step (include stop/replace, job reordering, and fake failures).
  - Do not force an engine for tape/model tests: some touch host effects and refuse `--engine vm` (e.g. `driver state model holds`). Use default engine selection or verify the exact command for that test first.
- **Check the whole contract**, not one symptom. Assert facts exposed by the real code rather than re-implementing the logic under test.
- **Keep generator ranges small** so collisions and boundaries occur frequently (a few names, integers near limits, short lists).
- **Fake only external services** via Blood test layers: `std.sys.MemFs` or `std.r#test.TempDir` for files, `std.sys.Clock.Test` / `Env.Test` for time and config, `std.sys.Stdio.Capture` for output.
  - Tests run **offline in synthetic homes only** (driver/fixture paths require an empty `.sigil-fixture` marker) and must never touch the network, real Keychain, real processes, or real clipboard.
- **`pkg/verify` drivers**: Current suites use native seeded/tape tests. Add `pkg/verify` only when warranted and already authorized in the manifests; check `blood map --sig 'verify.*'` instead of guessing signatures.

## Running tests

| Scope | Command | When to run |
| --- | --- | --- |
| Full smoke/unit suite | `mise run sigil:test` | Local PR verification |
| Targeted property test | `mise exec -- blood test --frozen -k 'NAME' --seeds 0:1000 --timeout 'FULL TEST NAME=120'` | When adding/changing a property |
| Targeted model test | `mise exec -- blood test --frozen -k 'NAME' --seeds 0:200 --timeout 'FULL TEST NAME=120'` | When adding/changing a model |
| Full seeded gate | `mise run sigil:test-seeded` | **Nightly CI only** — do not run locally |

### Blood test flag rules
- `--seeds START:COUNT` sweeps `COUNT` seeds from `START` (without it, a seeded test runs only seeds 0–7).
- With `--seed`, `--seeds`, `--fuzz`, `--replay`, or `--trace`, bare `--timeout SEC` is refused — pass `--timeout 'FULL TEST NAME=SEC'` (the full test name, not a `-k` substring; `.mise/tasks/sigil/test-seeded` uses 120s, or 300s for clipboard properties). Bare `--timeout SEC` is only for unseeded runs.
- A skipped test, a zero-trial run, or exit 2 (no match for `-k`) is not a pass.

## Proving a property or model can fail

Before relying on a new or non-trivial property/model test, verify it catches real bugs:

1. Copy the worktree to a disposable directory outside the repo:
   ```sh
   scratch=$(mktemp -d "${TMPDIR:-/tmp}/sigil-mutate.XXXXXX")
   rsync -a --exclude target --exclude dist ./ "$scratch/"
   ```
2. In the copy, break one line of code under test, run `mise run sigil:prepare-native` there if the test links native dependencies, and run the targeted seeded command from the copy root.
3. Inspect the minimized counterexample and replay it once:
   - `bt1_…` token: `mise exec -- blood test --replay bt1_…` (token alone, no targets or `-k`; add `--trace` to inspect one case).
   - Plain seeded case: `mise exec -- blood test --frozen --exact -k 'FULL TEST NAME' --seed N --timeout 'FULL TEST NAME=120'`.
4. Delete the scratch copy. Never plant a bug in the shared worktree.

If a test fails on unmodified code, replay the token or seed to confirm, keep the test, and report the counterexample, exact test name, seed or `bt1_` token, engine, and replay command. Never weaken a test to make it pass.
