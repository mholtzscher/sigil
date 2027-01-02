# Agent instructions

`docs/README.md` indexes the design contract (`docs/design/`) and contributor guides (`docs/guides/`). Read the relevant `docs/design/` spec before writing code.

## Codebase layout

- `core/` (`sigil_core`): data types, registry, search, frecency, settings schema, privacy policy (no UI dependencies). `core/store/` (`sigil_store`): config, history, atomic private writes.
- `shell/` (`sigil`): entry points, window drawing, headless rendering (no plugin package dependencies).
- `app/`: application loop, worker lifetimes, effect execution, window state, hotkeys, config, Settings, and shared fixture setup (`app/fixtures/`).
- `plugins/<name>/`: `model/` (pure Blood data package) and `runtime/` (live adapter, jobs, settings decoding, fixture builders), wired via `plugins/dispatch/`.
- `host/` (`sigil_host`), `https/` (`sigil_https`), `message/` (`sigil_message`): narrow platform bindings, HTTP transport, and pinned age encryption.

## Run the checks

Install the pinned Blood and Go toolchains (`mise.toml`, `mise.lock`, `workspace.blood`; Clang 16+ required) with `mise install --locked`. Run checks via `mise` tasks from the repo root (`.github/workflows/ci.yml` is the source of truth):

```sh
mise run sigil:prepare  # verify assets, build Go age archive, fetch Blood packages
mise run sigil:check    # blood --frozen check + lint
mise run sigil:build    # release binaries built into a temp dir outside the worktree
mise run sigil:test     # native smoke/unit suite
mise run sigil:ci       # full PR suite (prepare, check, build, test)
```

Do **not** run the full seeded gate (`mise run sigil:test-seeded`) locally — it is reserved for the nightly CI runner. For seeded property/model tests you add or modify, run only targeted `-k` commands (see `docs/guides/testing.md`).

To verify macOS packaging locally, run `mise run sigil:stage-macos "$OUT/mac"` (ad-hoc signing only; `$OUT/mac` must be an absolute, new path outside the worktree). When running ad-hoc `blood` commands directly, use `mise exec -- blood --frozen ...` after `mise run sigil:prepare-native`.

## Safety boundaries

- **Synthetic, offline tests only**: unit and store tests must use a synthetic `HOME` containing an empty `.sigil-fixture` marker; headless fixture captures run via the offline `sigil.fixture.main` binary (which has no `Env`/profile, network, keychain, process, or clipboard access).
- **No live app or installs**: never launch, install, notarize, or publish Sigil, and never take desktop/live captures without explicit user authorization (see `docs/guides/ui-screenshots.md` for the scoped live-test exception).

## Task-specific guides

- **Testing**: write plain `*_tests.blood` examples plus native Blood seeded property/model tests for behavior changes — read `docs/guides/testing.md`.
- **UI changes**: attach before/after fixture screenshots to the PR — read `docs/guides/ui-screenshots.md`.
- **New plugins**: read `docs/guides/adding-a-plugin.md`.
- **Releases**: read `docs/guides/releasing.md`.
