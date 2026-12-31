# Releasing Sigil

CI checks pull requests on macOS. Every push to `main` also runs CI.
After CI, signing, and notarization succeed, the workflow moves the `dev`
tag to that commit and updates the [Dev prerelease](https://github.com/mholtzscher/sigil/releases/tag/dev)
and its `dev.json` feed. Dev builds use the next patch after
`BUILD_VERSION` plus `-dev.<run number>`, for example `0.6.1-dev.42`.
They do not become GitHub's latest release.

## Publish Stable

1. Review the release-please PR. It updates `CHANGELOG.md` and `BUILD_VERSION`
   in `app/build_identity.blood`.
2. Merge the PR. Release-please creates the `v<version>` tag and a draft
   GitHub release. Actions builds Stable from that tagged commit, alongside
   the regular Dev build.
3. After the workflow signs, notarizes, and staples the app, it packages it
   as a ZIP and signs the ZIP for the updater. It attaches the ZIP,
   `SHA256SUMS`, and `stable.json` to the draft, then publishes it. The newest
   Stable release becomes GitHub's latest release and serves the Stable
   update feed.

Use `feat:`, `fix:`, and `perf:` Conventional Commits for changes that
belong in release notes. If a run fails for a transient reason, rerun the
failed jobs on the original run. Reruns do not replace assets on an already
published Stable release. If the tagged commit cannot build, fix `main`
and cut a new release instead of moving the tag.

## GitHub setup

Enable **Allow GitHub Actions to create and approve pull requests** under
**Settings → Actions → General** so release-please can open its PR.
Restrict these GitHub Actions environments to `main`:

- `apple-signing`: set `APPLE_CERTIFICATE_P12` (base64 of the Developer ID
  Application certificate and private key), `APPLE_CERTIFICATE_PASSWORD`,
  `APPLE_API_KEY` (the App Store Connect `.p8` contents),
  `APPLE_API_KEY_ID`, and `APPLE_API_ISSUER_ID`. Set `APPLE_TEAM_ID` as a
  GitHub Actions variable.
- `release`: set `SIGIL_UPDATE_SIGNING_KEY` to the Ed25519 PEM whose public
  key matches the checked-in `packaging/release-key.bin`. Do not rotate this
  key as part of a normal release: installed builds trust the current key.

One macOS runner runs the release checks and builds both packages on a
release-please merge. Only the signing step receives Apple credentials;
it signs, notarizes, and staples the apps on that same runner. A separate
Ubuntu job signs the final archive for the in-app updater and publishes
it. The updater checks size, SHA-256, and the `sigil.update.v1` signature.

## Build locally

On Apple Silicon with macOS 15 or newer and Clang 16 or newer, run
`mise install --locked`, then `mise exec -- bash` from the repo root.
Mise uses `mise.toml` and `mise.lock` to install the same Blood and Go
versions as CI. The host uses Blood's `std.crypto` for SHA-256 hashing
and Ed25519 verification. Build a local package into a temporary directory:

```sh
OUT=$(mktemp -d)
blood pkg fetch
scripts/stage-macos.sh "$OUT/mac"
codesign --verify --deep --strict "$OUT/mac/Sigil.app"
(cd "$OUT/mac" && shasum -a 256 -c SHA256SUMS)
```

The script builds the pinned Go age archive, signs the app
ad hoc, and writes a ZIP and checksum. It does not install, launch,
notarize, or publish. To run the CI checks locally or use synthetic
fixtures, follow [the agent instructions](../AGENTS.md#run-the-checks).
