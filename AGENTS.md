# Agent instructions

`docs/design.md` is the design contract. Read the sections for the area you change before you write code.

## Run the checks

Use `mise install --locked` and `mise exec -- bash` for the pinned Blood and Go toolchains; `mise.toml` and `mise.lock` pin the installed versions, and `workspace.blood` declares the workspace's Blood toolchain pin. Require `blood --version` to match the `toolchain` pin in `workspace.blood` (`$BLOOD_BIN` may name the binary; Clang 16+ is required). Run Blood commands from the repo root with `--frozen` so the lockfile cannot drift. CI (.github/workflows/ci.yml) is the source of truth.

Prepare the pinned native dependencies from the repo root first (verifies assets and builds the fresh Go age archive; `prepare_build` in the same script does this in an isolated copy for `scripts/stage-macos.sh`). Source `prepare-build.sh` in Bash: the default zsh fails because the script uses `BASH_SOURCE` and version splitting.

```bash
. scripts/prepare-build.sh
prepare_native_deps
```

Then, from the repo root:

```sh
blood pkg fetch
git diff --exit-code -- package.lock
blood --frozen check
blood --frozen lint
blood build --frozen --release sigil.main -o "$OUT/sigil"
blood build --frozen --release sigil.driver.main -o "$OUT/sigil-driver"
blood test --frozen --engine native --all-reaching --timeout 60
```

`$OUT` must be an empty absolute directory outside the worktree. CI runs these on macOS. To check packaging locally, run `scripts/stage-macos.sh "$OUT/mac"` (ad-hoc signing only — never install, notarize, publish, or launch the staged app in checks).

## Test with seeded properties and models

Write plain `test` blocks in `*_tests.blood` for single examples and boundaries. Test every behavior change beyond that with native Blood seeded tests beside the code:

- A property for a rule that holds for every input: `test "..." (seed: u64)`, drawing generated values from the seed. Decoding, validation, mapping, ranking, and round trips belong here.
- A model for code with history: `test "..." (seed: u64, mut t: std.Tape)` over generated action sequences against the real handlers, checking invariants after every step. Include stop and replace, job reordering, and failures from fakes. Do not force an engine for tape/model tests: some touch host effects and refuse `--engine vm` (for example `driver state model holds`). Let `test-seeded.sh` or the default engine selection pick, or verify the exact command for that test first.
- Check the whole contract, not one symptom. Assert facts the real code shows; don't re-implement the logic under test to compute the expected value.
- Keep generator ranges small so collisions and boundaries come up: a few names, integers near the limits, short lists.
- Give every run an explicit budget: state the seed count on the command line. With `--seed`/`--seeds`/`--fuzz`/`--replay`/`--trace`, a bare `--timeout SEC` is refused — use `--timeout 'FULL TEST NAME=SEC'` (the full test name, not the `-k` substring; the aggregate script below sets 120s, 300s for clipboard properties). Bare `--timeout SEC` is only for unseeded runs such as CI's `--all-reaching` smoke. A skipped test, a zero-trial run, or exit 2 (no match for `-k`) is not a pass.
- Fake only external services, through Blood test layers: `std.sys.MemFs` or `std.r#test.TempDir` for files, `std.sys.Clock.Test`/`Env.Test` for time and config, `std.sys.Stdio.Capture` for output. Tests run offline in synthetic homes only: never touch the network, the real keychain, real processes, or the real clipboard. Driver and fixture paths require a marked synthetic `HOME` (an empty `.sigil-fixture` file); the driver refuses any other home.
- The current suites use native seeded/tape tests. Add `pkg/verify` drivers (`verify.property`, `verify.spec`, ...) only when a failure mode warrants them and the dependency is already authorized in the manifests; check `blood map --sig 'verify.*'` for exact signatures instead of guessing.

Run the seeded gate from the checkout root (nightly CI runs it; it extracts seeded names per file, runs properties at 1,000 seeds and `*_model_tests.blood` at 200, and fails on a zero-pick):

```sh
scripts/test-seeded.sh
```

For a targeted iteration, run one test from the repo root with the same counts and no engine override, e.g.:

```sh
blood test --frozen -k 'driver state model holds' --seeds 0:200 --timeout 'driver state model holds over generated sequences=120'
blood test --frozen -k 'NAME' --seeds 0:1000 --timeout 'FULL TEST NAME=120'
```

(`--seeds START:COUNT` sweeps COUNT seeds from START; a plain seeded test with no sweep runs only seeds 0–7.)

Prove each property and model can fail before you rely on it:

1. Copy the worktree to a scratch directory: `rsync -a --exclude target --exclude dist ./ /tmp/opencode/<name>/`.
2. In the copy, break one line of the code under test, re-run `prepare_native_deps` there if the test links native dependencies, and run the same seeded command from the copy root.
3. Read the minimized counterexample, then replay it once: a `bt1_…` token with `blood test --replay bt1_…` (the token alone — no targets or `-k`; `--trace --replay bt1_…` shows one case), or one plain seeded case with `blood test --frozen --exact -k 'FULL TEST NAME' --seed N --timeout 'FULL TEST NAME=120'` (`--exact` also needs the full test name, not a substring).
4. Revert the copy. Never plant a bug in the shared worktree.

If a test fails on unmodified code, you may have found a real bug. Replay the token or seed to confirm it, keep the test, and report the counterexample, exact test name, seed or `bt1_` token, engine, and replay command. Don't weaken the test to make it pass.

## Screenshots for UI changes

A UI change is anything that changes what a window draws: views, layout, text, styles, or icons.
Show every changed screen in the PR description. Show before and after for existing screens and only after for new ones.

Fixture scenes are the default and are required for public PR evidence: every such capture runs with a synthetic `HOME` containing an empty `.sigil-fixture` marker, and headless scenes stay synthetic-only per `docs/design.md`. Live app/desktop captures and launching the live app are otherwise forbidden without explicit user authorization. Exception: when the user explicitly authorizes it for that session, you may run focused manual tests of the live app — including launching it for that scoped test — and take app-window-only screenshots or video (never the desktop or unrelated windows). Unit and seeded tests are unchanged: they still run offline in synthetic homes only. Keep live media local and outside the worktree, never commit it, and share or publish it only if the user separately approves that specific media after review. Frame and check live media to avoid exposing unrelated content and any credentials, clipboard history, or personal records beyond what the authorized test strictly requires. Live-test authorization does not authorize installs, destructive actions, or external writes; each needs its own authority. The numbered steps below are for fixture PR captures.

1. Add missing scenes to `scene_list()`/`scene_known()` in `app/fixtures/fixture.blood` (launcher scenes, with shared setup in `app/fixtures/` and plugin-specific setup in `plugins/<name>/runtime/`) or to `settings_scene_list()`/`settings_scene_known()` in `app/fixtures/settings_fixture.blood` (Settings scenes).
2. For existing screens, check out the PR's comparison (base) branch in a scratch worktree — `gh pr view --json baseRefName -q .baseRefName` for an existing PR, otherwise the PR's target branch — e.g. `git worktree add /tmp/opencode/<name>-base <comparison-branch>`. Copy any new scene entry and its fixture setup into this scratch worktree.
3. Build and capture in each worktree. Use `before` for the base and `after` for the PR in place of `WHEN`. Save every PNG outside both worktrees. Never commit screenshots.

   ```sh
   OUT=/tmp/opencode/shots/<when>   # empty dir outside both worktrees, per worktree
   mkdir -p /tmp/opencode/shots "$OUT/assets"
   . scripts/prepare-build.sh
   prepare_native_deps
   blood build --frozen --release sigil.main -o "$OUT/sigil"
   cp -R assets/generated/. "$OUT/assets/"
   cp -R assets/fixtures "$OUT/assets/"
   home=$(mktemp -d /tmp/opencode/shots/home.XXXXXX)
   : > "$home/.sigil-fixture"
   HOME="$home" "$OUT/sigil" --list-scenes
   HOME="$home" "$OUT/sigil" --scene NAME --snap /tmp/opencode/shots/launcher-NAME-WHEN.png
   HOME="$home" "$OUT/sigil" --settings-fixture --list-scenes
   HOME="$home" "$OUT/sigil" --settings-fixture --scene NAME --snap /tmp/opencode/shots/settings-NAME-WHEN.png
   ```

   The asset copy is required: a bare executable resolves its asset root to `$OUT/assets` (next to the binary), so `generated/*` lands directly in `$OUT/assets/` and `fixtures/` beside it, matching the fixture layout.

4. If text can wrap or overflow, capture narrow layouts too with `--size WxH`. Never capture Settings below 760pt wide — the fixture parser rejects it.
5. If you created a scratch worktree, run `git worktree remove --force /tmp/opencode/<name>-base` from the PR worktree to discard the scratch worktree and its temporary scene edits.
6. Check each PNG for rendering problems and private data. Attached images are public.
7. Write the full PR description in `FILE` beside the PNGs. Say what each screenshot shows with `![what it shows](./NAME.png)`. From that directory, run `gh pr create -R mholtzscher/sigil --head BRANCH --body-file FILE --attach ./NAME.png` or `gh pr edit <number> -R mholtzscher/sigil --body-file FILE --attach ./NAME.png` for an existing PR. Repeat `--attach` for each PNG. `gh` replaces the local paths with uploaded URLs.

## Swarm changes

Split any change that touches more than two files across parallel agents.

1. Plan the split by file. Each writer owns a list of files, including the files it creates. Lists don't overlap.
2. Have one writer land shared types and interfaces first. Start the other writers once that compiles.
3. Launch the remaining writers together. Each one runs only the checks for its own files and reports changed paths, check results, and anything left undone.
4. Integrate: compare `git status --porcelain -uall` with the file lists, then run the full checks once.
5. Review with four reviewers launched together: correctness against the brief, project standards and tests, the simplest solution with the least code, and the whole diff. Confirm each finding against the cited lines, send confirmed findings back to the writer that owns the file, and have one reviewer recheck the fixes.

Swarm test work the same way: one writer per area, each with its own test files and its own scratch copy for planted bugs.
