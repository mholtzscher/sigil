# Releasing Sigil

## One-time setup

Complete these steps **in order before merging this branch to `main`**. Every push triggers a release.

1. Make `mholtzscher/sigil` public.
2. Create the GitHub Actions environment `release`. Set its deployment branch rule to allow only the `main` branch. Required reviewers are optional. This branch restriction is the security boundary. Protect `main` and review workflow and `.github/release/` changes carefully: these scripts run in the job that holds the signing key.
3. Generate the key with OpenSSL 3 from the repository root. Keep the private key outside the checkout and back it up securely.

   ```sh
   mkdir -m 700 "$HOME/sigil-signing"
   key="$HOME/sigil-signing/sigil-update.pem"
   openssl genpkey -algorithm ed25519 -out "$key"
   openssl pkey -in "$key" -pubout -outform DER | tail -c 32 > shell/src/update/release-key.bin
   ```

4. Commit `shell/src/update/release-key.bin` (32 raw public bytes) on this branch, replacing the placeholder. Never commit the PEM file.
5. Set the environment secret:

   ```sh
   gh secret set SIGIL_UPDATE_SIGNING_KEY --env release < "$HOME/sigil-signing/sigil-update.pem"
   ```

## Publish

1. Bump `[package] version` in `shell/Cargo.toml`, update `Cargo.lock` and write `docs/releases/<version>.md`. Merge to `main` and confirm CI passes.
2. Run `gh workflow run release.yml --ref main -f channel=check`. Inspect the `signed` workflow artifact: both archives, `SHA256SUMS` and `stable.json`. This creates no tag or release. All channels require the real signing secret and a matching committed public key.
3. Confirm the commit and run `gh workflow run release.yml --ref main -f channel=stable`. The version must be untagged. GitHub creates `v<version>` at the built commit and marks the release latest. Check [stable.json](https://github.com/mholtzscher/sigil/releases/latest/download/stable.json) and install on both platforms.

Every push to `main` runs CI and, if it passes, replaces the `dev` prerelease and [dev.json](https://github.com/mholtzscher/sigil/releases/download/dev/dev.json). To publish manually, run `gh workflow run release.yml --ref main -f channel=dev`. Versions are `<package version>-dev.<run number>`. Bump to the next version after a stable release so dev builds sort above it.

## Trust and rotation

Build jobs have read-only access, no signing secrets, environment or OIDC token. The `sign-publish` job checks out only `.github/release/` and `shell/src/update/release-key.bin`. It compares each checksum file to the digest from the corresponding job and verifies the archive without executing or unpacking it. Only the signing step receives the private key. It verifies both signatures with the derived public key. Publishing uses `GITHUB_TOKEN` with contents write access and reads stable notes from the built commit.

For rotation, repeat steps 3–5 with a fresh key and coordinate the switch with a release. Existing installs trust the old key and must reinstall with the script. A seamless transition would require separate support for trusting both keys. If the old key is compromised, revoke access immediately and direct users to reinstall from a trusted release.

macOS bundles are ad-hoc signed. Users must grant Accessibility again after each update for paste to work.

## Installer tests

Use `SIGIL_INSTALL_FEED=file:///absolute/path/stable.json` to test a local feed and `SIGIL_INSTALL_NO_START=1` to skip Linux systemd calls. Both switches are for tests only. Set `HOME` and `XDG_DATA_HOME` to disposable directories first; the script still writes the install and receipt.
