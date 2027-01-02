# UI screenshots for PRs

Back to [Docs](../README.md).

A UI change is anything that changes what a window draws: views, layout, text, styles, or icons. Show every changed screen in the PR description — before and after for existing screens, after-only for new screens.

Fixture scenes are required for public PR evidence. The standalone `sigil-fixture` binary (`sigil.fixture.main`) is offline and deterministic by capability — `capture()` has no `Env`/`HOME`, network, Keychain, clipboard, process, or live-clock access — so headless scenes stay synthetic-only per [shell-and-settings.md](../design/shell-and-settings.md).

## Fixture capture workflow

1. **Add missing scenes**:
   - Launcher scenes: `launcher_scenes()` in `app/fixtures/fixture.blood` (shared setup in `app/fixtures/`, plugin-specific setup in `plugins/<name>/runtime/`).
   - Settings scenes: `settings_scenes()` in `app/fixtures/settings_fixture.blood`.

2. **Prepare a base-branch worktree** (for existing screens):
   - Find the comparison branch (`gh pr view --json baseRefName -q .baseRefName` for an existing PR, otherwise the target branch).
   - Add a scratch worktree outside the repo (`git worktree add "${TMPDIR:-/tmp}/sigil-base" <comparison-branch>`) and copy any new scene entry and fixture setup into it.

3. **Build and capture in each worktree** (`WHEN` = `before` for base, `after` for PR). Save every PNG outside both worktrees; never commit screenshots.

   ```sh
   shots="${TMPDIR:-/tmp}/sigil-shots"
   OUT="$shots/<when>"   # empty dir outside both worktrees, per worktree
   mkdir -p "$shots" "$OUT/assets"
   mise run sigil:prepare-native
   mise exec -- blood build --frozen --release sigil.fixture.main -o "$OUT/sigil-fixture"
   cp -R assets/generated/. "$OUT/assets/"
   cp -R assets/fixtures "$OUT/assets/"
   "$OUT/sigil-fixture" --list-scenes
   "$OUT/sigil-fixture" --scene NAME --snap "$shots/launcher-NAME-WHEN.png"
   "$OUT/sigil-fixture" --settings-fixture --list-scenes
   "$OUT/sigil-fixture" --settings-fixture --scene NAME --snap "$shots/settings-NAME-WHEN.png"
   ```

   To render either a launcher scene or a Settings scene in another theme or icon set, add `--theme SLUG` and/or `--icons SLUG` to the capture command. For example, `--scene theme --theme swiss --icons graphite` renders the theme reference rows with the Swiss theme and Graphite icons, `--scene toast --theme swiss` renders the Swiss toast, and `--settings-fixture --scene gif-streamer --theme graphite` uses the existing GIF streamer state with the Graphite theme.

   The asset copy is required because a bare executable resolves its asset root to `$OUT/assets` next to the binary.

4. **Check narrow layouts** with `--size WxH` whenever text can wrap or overflow. Never capture Settings below 760pt wide (the fixture parser rejects it).

5. **Clean up** any scratch worktree from the PR worktree:
   ```sh
   git worktree remove --force "${TMPDIR:-/tmp}/sigil-base"
   ```

6. **Inspect every PNG** for rendering bugs and private data (attached images are public).

7. **Attach to the PR**: write the full PR description in a file beside the PNGs using `![what it shows](./NAME.png)`, then run from that directory (repeating `--attach` for each PNG):
   ```sh
   gh pr create -R mholtzscher/sigil --head BRANCH --body-file FILE --attach ./NAME.png
   # or for an existing PR:
   gh pr edit <number> -R mholtzscher/sigil --body-file FILE --attach ./NAME.png
   ```

## Live-app manual test exception

Launching the live app or taking live captures is forbidden without explicit user authorization. When explicitly authorized for a scoped manual test in that session:
- Capture only the app window (never the desktop or unrelated windows).
- Keep all live media local and outside the worktree; never commit it, and share or publish it only after separate user review and approval.
- Frame and inspect captures to avoid exposing unrelated content, credentials, clipboard history, or personal records beyond what the test requires.
- Unit and seeded tests still run offline in synthetic homes only; live-test authorization does not authorize installs, destructive actions, or external writes.
