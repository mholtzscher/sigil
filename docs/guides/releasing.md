# Releasing Sigil

Back to [Docs](../README.md). See [HTTPS, verification, and updates](../design/network-and-updates.md) for update verification and install-receipt rules.

## Release channels

| Channel | Trigger | Version format | GitHub Release / Feed |
| --- | --- | --- | --- |
| **Dev** | Every push to `main` (after CI passes) | Next patch + `-dev.<run>` (e.g. `0.6.1-dev.42`) | Moves `dev` tag; updates [Dev prerelease](https://github.com/mholtzscher/sigil/releases/tag/dev) and `dev.json` (never latest) |
| **Stable** | Merging the `release-please` PR | `BUILD_VERSION` (e.g. `0.6.0`) | Creates `v<version>` tag; publishes latest release with ZIP, `SHA256SUMS`, and `stable.json` |

Both channels publish Developer ID-signed, notarized macOS builds and Ed25519-signed update feeds.

## Publishing Stable

1. Review the `release-please` PR (updates `CHANGELOG.md` and `BUILD_VERSION` in `app/build_identity.blood`).
2. Merge the PR. `release-please` creates the `v<version>` tag and a draft GitHub release; Actions builds Stable from that commit alongside the regular Dev build.
3. The macOS job signs, notarizes, staples, and zips the app; a separate Ubuntu job signs the final archive for the in-app updater and publishes the release.

- Use `feat:`, `fix:`, and `perf:` Conventional Commits for release-note entries.
- For transient failures, rerun failed jobs on the original run (reruns do not replace assets on an already-published Stable release). If a tagged commit cannot build, fix `main` and cut a new release rather than moving the tag.

## GitHub Actions setup

Enable **Allow GitHub Actions to create and approve pull requests** under **Settings → Actions → General**. Restrict these environments to `main`:

| Environment | Required secrets / variables |
| --- | --- |
| `apple-signing` | Secrets: `APPLE_CERTIFICATE_P12` (base64 Developer ID Application `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_API_KEY` (App Store Connect `.p8`), `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`. Variable: `APPLE_TEAM_ID`. |
| `release` | Secret: `SIGIL_UPDATE_SIGNING_KEY` (Ed25519 PEM matching checked-in `packaging/release-key.bin`). Do not rotate as part of a normal release — installed builds trust the current key. |

## Staging locally

On Apple Silicon (macOS 15+, Clang 16+), install the pinned toolchains with `mise install --locked` and stage an ad-hoc signed bundle into a temp directory:

```sh
OUT=$(mktemp -d)
mise run sigil:prepare
mise run sigil:stage-macos "$OUT/mac"
codesign --verify --deep --strict "$OUT/mac/Sigil.app"
(cd "$OUT/mac" && shasum -a 256 -c SHA256SUMS)
```

`sigil:stage-macos` builds the pinned Go age archive in an isolated temp tree, signs the app ad hoc, and writes the ZIP and `SHA256SUMS`. It never installs, launches, notarizes, or publishes. For standard checks, see [AGENTS.md](../../AGENTS.md#run-the-checks).
