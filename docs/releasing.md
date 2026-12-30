# Releasing Sigil — candidate checks only

This tree publishes nothing automatically. There is no release-please
job, no tag or GitHub release creation, and no live feed update. A
push to any branch publishes nothing and submits nothing, and
existing installs and live feeds stay untouched. Any future
publication needs a separate decision and process.

Two manual check workflows exist, and routine candidate checks use
only the first:

- **`.github/workflows/release.yml`** — check-only. It stages an ad-hoc
  macOS package and, on `main` only, Ed25519-signs it into a workflow
  artifact. It submits nothing to Apple.
- **`.github/workflows/blood-macos.yml`** — the one pre-existing
  exception. It is manual-only (`workflow_dispatch` on `main`
  only, no push or schedule trigger). Its `sign-macos` job, in the
  `apple-signing` environment with `SIGIL_BLOOD_MACOS=1` and
  `CHANNEL=check`, submits the bundle to Apple for notarization,
  then a `sign-check` job Ed25519-signs it into the
  `blood-macos15-arm64-signed-check-candidate` artifact. It still
  publishes no release, tag, or feed.

Do not dispatch `blood-macos.yml` as a routine check. Triggering it
sends a real submission to Apple under configured signing secrets, so
it needs fresh, explicit authorization for that dispatch. This guide
documenting the path is not that authorization.

## What a candidate check proves

The release workflow (`.github/workflows/release.yml`) is manual and
check-only:

```sh
gh workflow run release.yml --ref <branch> -f channel=check
```

It runs CI (`ci.yml`), then stages the macOS package (`build-macos`).
The `sign-check` job runs only from `main`, in the
`release` environment: it verifies the build digest, Ed25519-signs
the archive with `SIGIL_UPDATE_SIGNING_KEY`, generates `check.json`
inside the artifact, and uploads the `signed` workflow artifact.
`feed.sh` maps `CHANNEL=check` to channel and tag `check` — distinct
from Stable (`stable.json`, tag `v<version>`) and Dev (`dev.json`,
tag `dev`). The installed updater accepts only Stable and Dev and
rejects `check`, so this feed file can never be consumed as an update
even if copied out of the artifact. On
any other ref `sign-check` is skipped, so builds still run but no
signed artifact appears. `sign.sh` fails closed unless that secret
is an Ed25519 key whose public key matches
`packaging/release-key.bin`. This workflow publishes nothing
and submits nothing to Apple; the separate `blood-macos.yml` above
is the only Apple submission path in this tree. Treat the artifact as
a candidate for inspection only. Never promote it to Stable or Dev,
mark it latest, or point a feed at it: a macOS 15 build served to an
older client would install and then fail to run.

`plan.sh` accepts only a manual `workflow_dispatch` with
`channel=check` and refuses every other event or channel.
The manual release workflow tests the `SIGIL_BLOOD_MACOS=1` gate in `.github/release/`: with
that flag set, the signing scripts require `CHANNEL=check` and refuse
Stable or Dev. Both manual workflows set it together with `CHANNEL=check`
for macOS artifact verification and signing.

Local staging with `scripts/stage-macos.sh` is a third, purely
local path: it produces an ad-hoc signed bundle and zip on your
machine. It does not notarize, submit, or publish anything.

## Prerequisites

Run `mise install --locked` from the checkout, then `mise exec -- bash`.
This puts the same tools as CI on `PATH`, including when staging builds
in a temporary directory outside the checkout.

- **Blood 0.0.28.** `workspace.blood` pins `toolchain: "0.0.28"`.
  Verify `blood --version` reports 0.0.28 before you build
  (`$BLOOD_BIN` may name the binary).
- **Go 1.27.3** with `CGO_ENABLED=1`, for the reference age library
  archive under `message/age/`.
- **Clang 16 or newer.** Run the command blocks below in **bash**
  from the repository root. `prepare-build.sh` uses `BASH_SOURCE`
  to locate the checkout.
- **libsodium.** Preparation verifies the SHA-256 of the pinned
  libsodium 1.0.20 archive and builds it under `host/sodium/`.

## Check a build locally

From the repository root, prepare the native dependencies (libsodium
and the Go age archive) in one step:

```sh
blood --version
. scripts/prepare-build.sh
prepare_native_deps
```

Then, from the repo root, fetch dependencies and run the frozen checks.
Set `$OUT` to an empty absolute directory outside the checkout first
(`mkdir -p "$OUT"`). The lockfile must not drift, so check it right
after fetching:

```sh
blood pkg fetch
git diff --exit-code -- package.lock
blood --frozen check
blood --frozen lint
blood build --frozen --release sigil.main -o "$OUT/sigil"
blood build --frozen --release sigil.driver.main -o "$OUT/sigil-driver"
blood test --frozen --engine native --all-reaching --timeout 60
```

CI also runs the seeded gate from the repository root:

```sh
scripts/test-seeded.sh
```

Never smoke-test a built binary against your real `HOME`. Fixture
scenes and the driver require a marked synthetic home:

```sh
home=$(mktemp -d)
: > "$home/.sigil-fixture"
HOME="$home" "$OUT/sigil" --scene fixture
```

## Stage a candidate package

On Apple Silicon running macOS 15 or newer, give the stage script an
empty absolute output directory outside the checkout. It prepares
its own dependencies, signs the bundle ad hoc, and produces a zip and
`SHA256SUMS`. It does not install, launch, notarize, submit, or publish
the app.

```sh
scripts/stage-macos.sh "$OUT/mac"
codesign --verify --deep --strict "$OUT/mac/Sigil.app"
(cd "$OUT/mac" && shasum -a 256 -c SHA256SUMS)
```

## Identity and trust

The version comes from `BUILD_VERSION` in
`app/build_identity.blood` (development default `0.6.0`),
overridden by `SIGIL_VERSION` through
`scripts/release-identity.py`. The fixed Ed25519 public key is
the 32 bytes in `packaging/release-key.bin`. Update
verification is unchanged in intent: size, then SHA-256, then the
Ed25519 signature over the unchanged `sigil.update.v1` payload. A
candidate check exercises signing only in the `sign-check` job
above; it does not rotate keys, change channels, or touch a live feed.