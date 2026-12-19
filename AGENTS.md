# Agent instructions

`docs/design.md` is the design contract. Read the sections for the area you change before you write code.

## Run the checks

The pinned toolchain is in `rust-toolchain.toml`. Prefix every cargo command with `env -u RUSTUP_TOOLCHAIN` so a `RUSTUP_TOOLCHAIN` set in your environment doesn't override it.

```sh
env -u RUSTUP_TOOLCHAIN cargo fmt --all --check
env -u RUSTUP_TOOLCHAIN cargo clippy --workspace --all-targets -- -D warnings
env -u RUSTUP_TOOLCHAIN cargo test --workspace
```

CI runs these on Linux. On macOS it runs `cargo check`, `cargo clippy` and the `update` tests for the `sigil` crate.

## Test with tear

Test every behavior change with `tear-pbt` properties (`#[tear_pbt::test]`, dev-dependency `tear-pbt` at tag `v0.4.0`). Write plain unit tests only for single examples.

- Write a property for a rule that holds for every input: decoding, validation, mapping, ranking, round trips.
- Write a stateful property for code with history: generate a sequence of actions, run it against the real code, and check the invariants after every step. Include stop and replace, job reordering, and failures from fakes.
- Check the whole contract, not one symptom. Assert facts the real code shows. Don't re-implement the logic under test to compute the expected value.
- Keep generator ranges small so collisions and boundaries come up: a few names, integers near the limits, short lists.
- Give every property explicit budgets: `.slow_case_ms(Some(10_000)).total_generation_timeout_ms(Some(120_000))`.
- Fake only external services, such as a `Provider` trait or an in-memory vault. Tests never touch the network or the real keychain. Use `tempfile`, preferring `/dev/shm`.

Prove each property can fail before you rely on it:

1. Copy the worktree to a scratch directory: `rsync -a --exclude target ./ /tmp/opencode/<name>/`.
2. In the copy, break one line of the code under test and run the property with its own `CARGO_TARGET_DIR`.
3. Read the shrunk counterexample, then rerun the printed `PBT_REPLAY=tpbt2_… cargo test …` command once.
4. Revert the copy. Never plant a bug in the shared worktree.

If a property fails on unmodified code, you may have found a real bug. Replay the token to confirm it, keep the property, and report the counterexample and replay command. Don't weaken the property to make it pass.

Run `PBT_PROFILE=nightly` (1,000 cases) once on new properties to search deeper.

## Screenshots for UI changes

A UI change is anything that changes what a window draws: views, layout, text, styles, or icons.
Show every changed screen in the PR description. Show before and after for existing screens and only after for new ones.

Capture only fixture scenes with `--scene`. Never capture the live app or desktop. They can show clipboard history, API keys, app lists, paths, or usernames.

1. Add missing scenes to the `scenes` list in `spec()`. Launcher scenes take `&mut Shell` in `shell/src/main.rs`. Set up launcher fixtures in `shell/src/fixture.rs`. Settings scenes take `&mut Preferences` in `shell/src/settings/mod.rs`.
2. For existing screens, run `git worktree add /tmp/opencode/<name>-base origin/main`. Copy any new scene entry and its fixture setup into this scratch worktree. Run `export CARGO_TARGET_DIR="$PWD/target"` there before building.
3. Build and capture in each worktree. Use `before` for the base and `after` for the PR in place of `WHEN`. Save every PNG outside both worktrees. Never commit screenshots.

   ```sh
   mkdir -p /tmp/opencode/shots
   env -u RUSTUP_TOOLCHAIN cargo build -p sigil
   ./target/debug/sigil --list-scenes
   ./target/debug/sigil --scene NAME --snap /tmp/opencode/shots/launcher-NAME-WHEN.png
   ./target/debug/sigil --settings-fixture --list-scenes
   ./target/debug/sigil --settings-fixture --scene NAME --snap /tmp/opencode/shots/settings-NAME-WHEN.png
   ```

4. If text can wrap or overflow, capture narrow layouts too with `--size WxH`. Never capture settings below 760 pixels wide. Headless mode skips that limit.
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