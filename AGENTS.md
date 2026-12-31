# Agent instructions

`docs/design.md` is the design contract. Read the sections for the area you change before writing code.

## Codebase layout

- `core/` (`sigil_core`): data types, registry, search, frecency, settings schema, privacy policy (no UI dependencies). `core/store/` (`sigil_store`): config, history, atomic private writes.
- `shell/` (`sigil`): entry points, window drawing, headless rendering (no plugin package dependencies).
- `app/`: application loop, worker lifetimes, effect execution, window state, hotkeys, config, Settings, and shared fixture setup (`app/fixtures/`).
- `plugins/<name>/`: `model/` (pure Blood data package) and `runtime/` (live adapter, jobs, settings decoding, fixture builders), wired via `plugins/dispatch/`.
- `host/` (`sigil_host`), `https/` (`sigil_https`), `message/` (`sigil_message`): narrow platform bindings, HTTP transport, and pinned age encryption.

## Run the checks

Use `mise install --locked` and `mise exec -- bash` for the pinned Blood and Go toolchains (`mise.toml`, `mise.lock`, and `workspace.blood`; Clang 16+ required). Run Blood commands from the repo root with `--frozen`. `.github/workflows/ci.yml` is the source of truth.

Prepare native dependencies first in **bash** (not zsh — `prepare-build.sh` uses `BASH_SOURCE` and bash array splitting):

```bash
. scripts/prepare-build.sh
prepare_native_deps
```

Then from the repo root (`$OUT` must be an empty absolute directory outside the worktree):

```sh
blood pkg fetch
git diff --exit-code -- package.lock
blood --frozen check
blood --frozen lint
blood build --frozen --release sigil.main -o "$OUT/sigil"
blood build --frozen --release sigil.driver.main -o "$OUT/sigil-driver"
blood test --frozen --engine native --all-reaching --timeout 60
scripts/test-seeded.sh
```

To verify macOS packaging locally, run `scripts/stage-macos.sh "$OUT/mac"` (ad-hoc signing only).

## Safety boundaries

- **Synthetic, offline tests only**: tests and fixture scenes must use a synthetic `HOME` containing an empty `.sigil-fixture` marker and never touch the network, real keychain, real processes, or real clipboard.
- **No live app or installs**: never launch, install, notarize, or publish Sigil, and never take desktop/live captures without explicit user authorization (see `docs/ui-screenshots.md` for the scoped live-test exception).

## Task-specific guides

- **Testing**: write plain `*_tests.blood` examples plus native Blood seeded property/model tests for behavior changes — read `docs/testing.md` for conventions, flags, and failure-proof checks.
- **UI changes**: attach before/after fixture screenshots to the PR — read `docs/ui-screenshots.md`.
- **Releases**: read `docs/releasing.md`.
