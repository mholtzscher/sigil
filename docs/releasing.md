# Releasing Sigil

## One-time setup

Before merging this branch, go to **Settings** → **Actions** → **General** → **Workflow permissions**. Enable **Allow GitHub Actions to create and approve pull requests**. Without this permission, release-please cannot open the release PR.

1. Make `mholtzscher/sigil` public.
2. Create the GitHub Actions environment `release`. Set its deployment branch rule to allow only the `main` branch. Required reviewers are optional. This branch restriction is the security boundary. Protect `main` and review workflow and `.github/release/` changes carefully: these scripts run in the job that holds the signing key.
3. Generate the key with OpenSSL 3 from the repository root. Keep the private key outside the checkout and back it up securely.

   ```sh
   mkdir -m 700 "$HOME/sigil-signing"
   key="$HOME/sigil-signing/sigil-update.pem"
   openssl genpkey -algorithm ed25519 -out "$key"
   openssl pkey -in "$key" -pubout -outform DER | tail -c 32 > shell/src/update/release-key.bin
   ```

4. Commit `shell/src/update/release-key.bin` (32 raw public bytes) when you set up signing. Never commit the PEM file.
5. Set the environment secret:

   ```sh
   gh secret set SIGIL_UPDATE_SIGNING_KEY --env release < "$HOME/sigil-signing/sigil-update.pem"
   ```

6. Create the GitHub Actions environment `apple-signing`, restricted to deployments from `main`. Add these environment secrets:
   - `APPLE_CERTIFICATE_P12`: base64 of a `.p12` containing the Developer ID Application certificate and its private key.
   - `APPLE_CERTIFICATE_PASSWORD`: the password for that `.p12`.
   - `APPLE_API_KEY`: raw contents of the App Store Connect API key `.p8` file, authorized for notarization.
   - `APPLE_API_KEY_ID` and `APPLE_API_ISSUER_ID`: that API key's ID and issuer ID.
   Set the repository variable `APPLE_TEAM_ID` to the 10-character team ID (a variable, not a secret). Only the `sign-macos` step receives the Apple secrets.

## Publish

1. Review the release PR that release-please opens or updates on each push to `main`. Check the version in `shell/Cargo.toml` and `Cargo.lock` and the new entry in `CHANGELOG.md`.
2. Merge the PR to approve the release. The PR skips CI because release-please uses `GITHUB_TOKEN`. A separate release-please job creates the draft and tag before builds start. The job that updates the PR cannot block builds or publication.
3. Check the release assets and install on both platforms. Only a version newer than the latest stable becomes latest. Stable installs see that version in [stable.json](https://github.com/mholtzscher/sigil/releases/latest/download/stable.json) on their next check.

A push to `main` publishes stable only when `v<Cargo version>` points to that push's commit. Otherwise it publishes dev. The workflow runs CI before signing.

To include a change in the release notes, use a Conventional Commit on `main`: `feat:` for features, `fix:` for bug fixes, or `perf:` for performance improvements. Before 1.0, `feat:` bumps the minor version and `fix:` bumps the patch. The notes omit `chore`, `ci`, `test`, `docs`, `refactor`, and `build`. The workflow adds the macOS Accessibility reminder to the changelog entry when it publishes.

### Recover a failed stable release

For a transient failure, select **Re-run failed jobs** on the original run. The tag still points to the same commit, so the retry publishes stable.

If the merge commit cannot build, retrying it cannot fix the build.

1. Delete the draft release. Keep its tag `v<version>`: release-please falls back to the tag to find where the next release's notes start.
2. Merge a `fix:` commit into `main` to repair the build.
3. Review and merge the new release PR. Release-please proposes the next patch because `.release-please-manifest.json` already records the broken version.

### Check a build

Run `gh workflow run release.yml --ref main -f channel=check`. Inspect both archives, `SHA256SUMS`, and `stable.json` in the `signed` artifact. This run signs the build and publishes nothing.

### Check a signed Blood macOS build (not a release)

```sh
gh workflow run blood-macos.yml --ref main
```

Manual `workflow_dispatch` on `main` only, using the `apple-signing` (step 6) and `release` environments; independent of Linux compat CI in `ci.yml`. The hosted run builds macOS 15 arm64, uploads intermediate `macos`/`macos-signed` artifacts, sends the bundle to Apple for notarization, Ed25519-signs it, and uploads `blood-macos15-arm64-signed-check-candidate`. That final artifact is a signed candidate, not a published release — the run publishes no GitHub release or feed and promotes nothing. Never publish it to stable/dev, mark it latest, or migrate a feed to it: macOS 13–14 Rune clients may install it and cannot run it.

Gates: `SIGIL_BLOOD_MACOS=1` requires `CHANNEL=check` in `sign-macos.sh`, `verify-artifacts.sh`, `sign.sh`, and `feed.sh` (unset keeps the Rune two-target behavior). The workflow passes the Apple secrets as step environment from the start; `sign-macos.sh` writes them to private files/a temporary keychain only after the build digest and bundle inventory pass. Notarization must return `Accepted`.

### Publish a dev build

Pushes to `main` that do not publish stable replace the `dev` prerelease and [dev.json](https://github.com/mholtzscher/sigil/releases/download/dev/dev.json) after CI passes. A release merge publishes only stable. Dev installs get their next build on the following push to `main`.

To publish manually, run `gh workflow run release.yml --ref main -f channel=dev`. Dev builds use the next patch after the Cargo version, so they sort above stable. For example, Cargo version `0.1.0` gives `0.1.1-dev.<run number>`.

## Trust and rotation

Build jobs have read-only access, no signing secrets, environment or OIDC token. The `sign-publish` job checks out only `.github/release/` and `shell/src/update/release-key.bin`. It compares each checksum file to the digest from the corresponding job and verifies the archive without executing or unpacking it. Only the signing step receives the private key. It verifies both signatures with the derived public key. Publishing uses `GITHUB_TOKEN` with contents write access.

For rotation, repeat steps 3–5 with a fresh key and coordinate the switch with a release. Existing installs trust the old key and must reinstall with the script. A seamless transition would require separate support for trusting both keys. If the old key is compromised, revoke access immediately and direct users to reinstall from a trusted release.

macOS bundles are ad-hoc signed. Users must grant Accessibility again after each update for paste to work.

## Installer tests

Use `SIGIL_INSTALL_FEED=file:///absolute/path/stable.json` to test a local feed and `SIGIL_INSTALL_NO_START=1` to skip Linux systemd calls. Both switches are for tests only. Set `HOME` and `XDG_DATA_HOME` to disposable directories first; the script still writes the install and receipt.
