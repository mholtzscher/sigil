# Releasing Sigil — candidate checks only

This tree publishes nothing automatically. There is no release-please
job, no tag or GitHub release creation, and no live feed update. A
push to any branch publishes nothing and submits nothing, and
existing installs and live feeds stay untouched. Any future
publication needs a separate decision and process.

Two manual check workflows exist, and routine candidate checks use
only the first:

- **`.github/workflows/release.yml`** — check-only. It stages ad-hoc
  packages and, on `main` only, Ed25519-signs them into a workflow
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

It runs CI (`ci.yml`), then stages both packages (`build-macos`,
`build-linux`). The `sign-check` job runs only from `main`, in the
`release` environment: it verifies the build digests, Ed25519-signs
the archives with `SIGIL_UPDATE_SIGNING_KEY`, generates `check.json`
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
`channel=check` and refuses every other event or channel. Separately,
CI tests the `SIGIL_BLOOD_MACOS=1` gate in `.github/release/`: with
that flag set, the signing scripts require `CHANNEL=check` and refuse
Stable or Dev. `release.yml` does not set the flag; `blood-macos.yml`
sets it together with `CHANNEL=check`.

On macOS only, run the signing test locally from the repo root:

```sh
blood run --frozen .github/release/test-macos-signing.blood
```

It runs the signing logic against stubs in an isolated home. It does
no real signing or notarization.

Local staging with `scripts/stage-macos.sh` is a third, purely
local path: it produces an ad-hoc signed bundle and zip on your
machine. It does not notarize, submit, or publish anything.

## Prerequisites

Use stock tools; do not build Blood, Go, or libsodium from this repo.

- **Blood 0.0.28.** `workspace.blood` pins `toolchain: "0.0.28"`.
  Verify `blood --version` reports 0.0.28 before you build
  (`$BLOOD_BIN` may name the binary).
- **Go 1.27.3** with `CGO_ENABLED=1`, for the reference age library
  archive under `message/age/`.
- **Clang 16 or newer** and the platform libraries below. No Cargo or
  rustc step builds Sigil. Run the command blocks below in **bash**
  from the repository root: `prepare-build.sh` locates the checkout
  through `BASH_SOURCE`, so sourcing it from another shell fails.
- **libsodium.** On Linux, install `libsodium-dev` and preparation
  copies the system static library and headers into
  `host/sodium/`. On macOS, preparation builds the pinned
  libsodium 1.0.20 (SHA-256 checked by `scripts/prepare-sodium.sh`)
  into the same directory.
- **Linux only:** `libsecret-1-dev` for the Secret Service keyring,
  plus the libraries CI installs:

  ```sh
  sudo apt-get install clang pkg-config libxkbcommon-dev libwayland-dev \
    libvulkan1 mesa-vulkan-drivers libxcb1-dev libxcb-randr0-dev \
    libxcb-xfixes0-dev libxcb-keysyms1-dev libx11-dev libxkbfile-dev \
    libharfbuzz-dev libfontconfig-dev libfreetype-dev libdbus-1-dev \
    libglib2.0-dev libsqlite3-dev libsecret-1-dev libsodium-dev
  ```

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

The stage scripts run standalone: each prepares its own dependencies
and needs the prerequisites above, not a manual preparation step.
Give each an empty absolute output directory outside the checkout.
Neither script installs, launches, notarizes, submits, or publishes
anything; `stage-macos.sh` signs ad-hoc only.

```sh
# macOS 15 or newer, Apple Silicon: ad-hoc signed Sigil.app, zip, SHA256SUMS
scripts/stage-macos.sh "$OUT/mac"

# Debian 12 x86_64, inside a disposable container only: one-file tarball and SHA256SUMS
WGPU_ZIP=/absolute/path/wgpu-linux-x86_64-release.zip \
  scripts/stage-linux.sh "$OUT/linux"
```

Linux staging has one extra, staging-only requirement: Blood 0.0.28's
external UI consumes system SDK headers, so the verified wgpu-native
v29 SDK headers must be at `/usr/local/include/webgpu`, matching the
`include/webgpu/` tree inside `$WGPU_ZIP` byte for byte. `stage-linux.sh`
checks this and refuses mismatches or symlinks. CI populates that path
in its disposable Debian container by calling
`.github/release/prepare-wgpu-headers.sh` there before staging. Run
that helper **only inside a disposable container** — never on a real
host or system install. Normal check and development builds that do
not stage Linux need none of these headers.

`stage-linux.sh` verifies the `wgpu-native` v29.0.1.1 zip by SHA-256,
keeps the extracted library in its temporary isolated work tree,
strictly verifies the staged binary, and checks the result against
the Debian 12 library ceiling. That graphics library is an external
pinned dependency; no Sigil build step compiles Rust. Verify the
output before you use it:

```sh
codesign --verify --deep --strict "$OUT/mac/Sigil.app"   # macOS
(cd "$OUT/linux" && sha256sum -c SHA256SUMS)             # Linux
```

## Identity and trust

The version comes from `BUILD_VERSION` in
`shell/build_identity.blood` (development default `0.6.0`),
overridden by `SIGIL_VERSION` through
`scripts/release-identity.py`. The fixed Ed25519 public key is
the 32 bytes in `packaging/release-key.bin`. Update
verification is unchanged in intent: size, then SHA-256, then the
Ed25519 signature over the unchanged `sigil.update.v1` payload. A
candidate check exercises signing only in the `sign-check` job
above; it does not rotate keys, change channels, or touch a live feed.