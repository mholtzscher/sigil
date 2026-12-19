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

## Swarm changes

Split any change that touches more than two files across parallel agents.

1. Plan the split by file. Each writer owns a list of files, including the files it creates. Lists don't overlap.
2. Have one writer land shared types and interfaces first. Start the other writers once that compiles.
3. Launch the remaining writers together. Each one runs only the checks for its own files and reports changed paths, check results, and anything left undone.
4. Integrate: compare `git status --porcelain -uall` with the file lists, then run the full checks once.
5. Review with four reviewers launched together: correctness against the brief, project standards and tests, the simplest solution with the least code, and the whole diff. Confirm each finding against the cited lines, send confirmed findings back to the writer that owns the file, and have one reviewer recheck the fixes.

Swarm test work the same way: one writer per area, each with its own test files and its own scratch copy for planted bugs.