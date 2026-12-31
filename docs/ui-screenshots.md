# UI screenshots for PRs

A UI change is anything that changes what a window draws: views, layout, text, styles, or icons. Show every changed screen in the PR description — before and after for existing screens, after-only for new screens.

Fixture scenes are required for public PR evidence: every capture runs with a synthetic `HOME` containing an empty `.sigil-fixture` marker, and headless scenes stay synthetic-only per [design.md](design.md).

## Fixture capture workflow

1. **Add missing scenes** to:
   - `scene_list()` / `scene_known()` in `app/fixtures/fixture.blood` for launcher scenes (shared setup in `app/fixtures/`, plugin-specific setup in `plugins/<name>/runtime/`).
   - `settings_scene_list()` / `settings_scene_known()` in `app/fixtures/settings_fixture.blood` for Settings scenes.

2. **Prepare a base-branch worktree** (for existing screens):
   - Find the comparison branch (`gh pr view --json baseRefName -q .baseRefName` for an existing PR, otherwise the PR's target branch).
   - Create a scratch worktree outside the repo, e.g. `git worktree add "${TMPDIR:-/tmp}/sigil-base" <comparison-branch>`, and copy any new scene entry and its fixture setup into it.

3. **Build and capture in each worktree** (`WHEN` = `before` for base, `after` for PR). Save every PNG outside both worktrees; never commit screenshots.

   ```bash
   shots="${TMPDIR:-/tmp}/sigil-shots"
   OUT="$shots/<when>"   # empty dir outside both worktrees, per worktree
   mkdir -p "$shots" "$OUT/assets"
   . scripts/prepare-build.sh
   prepare_native_deps
   blood build --frozen --release sigil.main -o "$OUT/sigil"
   cp -R assets/generated/. "$OUT/assets/"
   cp -R assets/fixtures "$OUT/assets/"
   home=$(mktemp -d "$shots/home.XXXXXX")
   : > "$home/.sigil-fixture"
   HOME="$home" "$OUT/sigil" --list-scenes
   HOME="$home" "$OUT/sigil" --scene NAME --snap "$shots/launcher-NAME-WHEN.png"
   HOME="$home" "$OUT/sigil" --settings-fixture --list-scenes
   HOME="$home" "$OUT/sigil" --settings-fixture --scene NAME --snap "$shots/settings-NAME-WHEN.png"
   ```

   The asset copy is required: a bare executable resolves its asset root to `$OUT/assets` next to the binary, so `generated/*` lands directly in `$OUT/assets/` with `fixtures/` beside it.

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

Launching the live app or taking live captures is forbidden without explicit user authorization. When the user explicitly authorizes a scoped manual test for that session:
- Capture only the app window (never the desktop or unrelated windows).
- Keep all live media local and outside the worktree; never commit it, and share or publish it only if the user separately approves that specific media after review.
- Frame and inspect captures to avoid exposing unrelated content, credentials, clipboard history, or personal records beyond what the authorized test requires.
- Unit and seeded tests still run offline in synthetic homes only; live-test authorization does not authorize installs, destructive actions, or external writes.
