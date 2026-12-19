## Feature: Releases and in-app self-update (Hex-style)

Status: **approved** (2026-12-19, in Plannotator). Implementation deviation approved during work: `stage` also takes the target key and `Target`. Decisions already made by the user:

- Follow Hex's model: the app updates itself.
- Publish a dev pre-release on every push to `main`.
- Host releases and the update feed in this repository, after it is made public.
- Sign every artifact with our own Ed25519 key, because there is no Apple Developer ID yet.
- First install is by script. mise is no longer an install channel.

Reference implementation: [anomalyco/hex](https://github.com/anomalyco/hex) at `26e54a8` (MIT). The updater code
adapted from Hex's `src/updater/{protocol,transport,staging,macos,linux}.rs` keeps Hex's copyright notice in each
file header and in `THIRD_PARTY_NOTICES.md`.

### Problem Statement
**Who:** people running Sigil on macOS (Apple Silicon) or Linux (x86_64).
**What:** there is no release pipeline and no install method, so the only way to get a new version is to build from source.
**Why it matters:** every fix needs a manual rebuild, and nobody else can use the app.
**Evidence:** the repository has no workflows, tags or packaging; `shell/Cargo.toml` is at `0.1.0`.

### Proposed Solution
> On 2026-12-19, release-please replaced the manual stable run and `docs/releases/` notes.
> See [Releasing Sigil](../docs/releasing.md) for the current procedure.

**Release.** A `Release` GitHub Actions workflow builds and publishes everything from one commit. A push to `main`
publishes a dev build to a rolling `dev` pre-release. A manual run (`gh workflow run release.yml -f channel=stable`)
publishes a stable build: it requires release notes at `docs/releases/<version>.md`, tags `v<version>`, and creates
the GitHub Release with those notes. As in Hex, build jobs hold no secrets. A single sign-and-publish job, running in
the `release` environment, holds the Ed25519 key, signs the artifacts, writes the feed and uploads everything.

**Feed.** Each release includes a `<channel>.json` manifest. For each target it lists the artifact URL, size, SHA-256
and a detached Ed25519 signature. The app reads the stable feed from
`https://github.com/mholtzscher/sigil/releases/latest/download/stable.json` (GitHub's `latest` skips
pre-releases) and the dev feed from `https://github.com/mholtzscher/sigil/releases/download/dev/dev.json`.

**Updater.** The shell checks the feed 10 s after launch, then hourly on the stable channel or every 10 min on dev.
When the feed offers a newer version, the shell:

1. Downloads the artifact to the cache directory.
2. Checks its size, its SHA-256, and its Ed25519 signature against the public key compiled into the binary.
3. Stages it and shows a root item **Restart to Update Sigil (v0.3.0)**.

Choosing that item installs the staged version and relaunches. Quitting with an update staged also installs it.

- **macOS:** the new `.app` bundle replaces the old one at the same path, so the path and the login item stay valid.
- **Linux:** the new version goes into `versions/<version>/`, and the `current` symlink switches to it.

The app updates itself only when the install script installed it. Any other copy (a source build, a debug build, or a
copy moved elsewhere) gets a **Download Sigil v0.3.0** item that opens the release page instead.

**Install.** `curl -fsSL https://raw.githubusercontent.com/mholtzscher/sigil/main/install.sh | sh` reads the stable
feed, downloads and checks the artifact, installs it, writes an install receipt, and starts the app.

- **macOS:** installs `~/Applications/Sigil.app`.
- **Linux:** installs `~/.local/share/sigil/versions/<v>/sigil`, a `current` symlink, a `~/.local/bin/sigil`
  link, and a systemd user unit that starts the app at login.

### Scope & Deliverables
| ID | Outcome | Effort | Owning paths | Depends on | Acceptance |
|----|---------|--------|--------------|------------|------------|
| D1 | Version handling: `sigil --version`, handled before Rune's `--` tooling branch; dev builds take their version from a build-time `SIGIL_VERSION` override | S | `shell/src/main.rs`, `shell/build.rs` (new) | – | A1 |
| D2 | Feed types, parsing, target and version selection, signed-message format | M | `shell/src/update/feed.rs` | – | A2, A3 |
| D3 | Download, size/SHA-256/Ed25519 verification, staging in the cache dir | M | `shell/src/update/{download,verify,stage}.rs`, `shell/src/update/release-key.bin` | D2 | A4, A5 |
| D4 | Installing an update: macOS bundle swap and relaunch; Linux `versions/` + `current` symlink and restart; install-receipt detection | L | `shell/src/update/{macos,linux,receipt}.rs`, `shell/src/os/macos.rs` | D3 | A6, A7, A8 |
| D5 | Shell integration: `[updates]` config, scheduled and manual checks, root items (Check for Updates, Restart to Update, Download), HUD messages, install on quit, launch-at-login toggle | L | `shell/src/update/mod.rs`, `shell/src/config.rs`, `shell/src/shell.rs`, `shell/src/effects.rs`, `shell/src/streamer.rs`, `shell/src/login.rs` (new), `shell/Cargo.toml` | D2–D4 | A9, A10, A11 |
| D6 | Packaging scripts: an ad-hoc signed macOS `.app` (Info.plist with `LSUIElement`) zipped with `ditto`; a Linux tarball | M | `packaging/macos/Info.plist`, `scripts/build-macos-app.sh`, `scripts/build-linux.sh` | D1 | A12 |
| D7 | Workflows: `ci.yml` (PRs and `main`: fmt, clippy and tests on Linux; check and clippy on macOS); `release.yml` (plan → build-macos, build-linux → sign-publish → github) | L | `.github/workflows/{ci,release}.yml`, `.github/release/{plan,sign,feed,publish}.sh` | D6 | A13, A14, A15 |
| D8 | Install script | M | `install.sh` | D7 | A16 |
| D9 | Docs: release procedure, install instructions, design contract, third-party notices | S | `docs/releasing.md` (new), `docs/releases/0.1.0.md` (new), `README.md` (new), `docs/design.md`, `THIRD_PARTY_NOTICES.md` (new) | D1–D8 | A17 |

### Non-Goals
- mise, Homebrew, AUR, Nix, `.deb`/`.rpm`, DMG, Windows, Linux ARM64, Intel Macs.
- Apple Developer ID signing and notarization. That comes in a later change; the feed and verifier leave room for it.
- Delta updates, staged rollouts (`rollout_percent`), required updates, and showing release notes inside the app.
- Hosting outside GitHub: no release service, bucket or Pages site.

### Types

```rust
// shell/src/update/feed.rs — new. Mirrors Hex's protocol.rs, trimmed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feed {
    pub schema: u32,               // must be 1
    pub app: String,               // must be "sigil"
    pub channel: Channel,          // must match the channel requested
    pub release: Release,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub version: semver::Version,  // stable "0.3.0"; dev "0.3.0-dev.42" (next version + run number)
    pub published_at: String,      // RFC 3339, informational
    pub notes_url: String,         // GitHub release page; opened by "Download" items
    pub targets: BTreeMap<String, Target>, // keys: "macos-arm64", "linux-x64"
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub url: String,               // must start with https://github.com/mholtzscher/sigil/releases/download/
    pub size: u64,                 // ≤ 256 MiB
    pub sha256: String,            // 64 lowercase hex
    pub signature: String,         // base64 of the 64-byte Ed25519 signature
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Channel { #[default] Stable, Dev }

/// What the shell should do after a check.
pub enum Offer {
    UpToDate,
    Newer { version: semver::Version, target: Target, notes_url: String },
}
```

Signed message (`verify.rs`). It names the target and version, so a signature can't be reused for another target or
version:

```text
sigil.update.v1\n<target key>\n<version>\n<sha256 hex>\n
```

```rust
// shell/src/update/receipt.rs — new. Written by install.sh, read by the app; never written by the app.
// macOS: ~/Library/Application Support/sigil/install.json
// Linux: $XDG_DATA_HOME/sigil/install.json
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub schema: u32,               // 1
    pub method: String,            // "script"
    pub root: PathBuf,             // macOS: the .app path; Linux: ~/.local/share/sigil
}

// shell/src/update/mod.rs — new. UI-thread state owned by Shell.
pub enum Phase {
    Idle,
    Checking { manual: bool },
    Downloading { version: semver::Version },
    Staged { version: semver::Version, staged: PathBuf },      // installs the app may update
    Available { version: semver::Version, notes_url: String }, // installs the app must not modify
    Failed { at: SystemTime },     // retry after 1 min, doubling up to 1 h; reset on success
}
```

```rust
// shell/src/config.rs — modify: new [updates] table.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub struct UpdateSettings {
    pub channel: Channel,          // "stable" (default) | "dev"
    pub check: bool,               // default true; false disables automatic checks, manual still works
}
```

Running version: `option_env!("SIGIL_VERSION")` when CI sets it, else `env!("CARGO_PKG_VERSION")`. Updates are
off in debug builds, in fixture and headless scenes, and when `SIGIL_DISABLE_UPDATES=1`.

### Interfaces

```rust
// feed.rs
pub fn parse(bytes: &[u8], channel: Channel) -> Result<Feed, FeedError>;
pub fn select(feed: &Feed, running: &semver::Version, target: &str) -> Offer; // Newer only when strictly greater
pub fn current_target() -> &'static str; // "macos-arm64" | "linux-x64"; other platforms: updates disabled

// verify.rs
pub fn verify(bytes: &[u8], target_key: &str, version: &Version, t: &Target) -> Result<(), VerifyError>;
//   checks len == t.size, sha256 == t.sha256, then Ed25519 verify_strict against include_bytes!("release-key.bin")

// download.rs — ureq agent, https_only, max 5 redirects (GitHub → objects.githubusercontent.com),
// 30 s connect / 10 min global timeout, body capped at Target.size + 1, User-Agent "sigil/<version>".
pub fn fetch_feed(channel: Channel, etag: Option<&str>) -> Result<Option<(Vec<u8>, Option<String>)>, NetError>;
pub fn fetch_artifact(t: &Target) -> Result<Vec<u8>, NetError>;

// stage.rs — cache_dir/updates/<version>/; macOS unpacks the zip with `ditto -x -k`, then checks that
// Contents/Info.plist has CFBundleIdentifier == "com.mholtzscher.sigil" and CFBundleShortVersionString == version.
pub fn stage(bytes: Vec<u8>, version: &Version, cache: &Path) -> Result<PathBuf, StageError>;

// macos.rs
pub fn self_update_root() -> Option<PathBuf>; // running bundle == receipt.root, writable, not translocated
pub fn install(staged_app: &Path, installed_app: &Path) -> io::Result<()>;   // renamex_np(RENAME_SWAP), then remove old copy
pub fn relaunch_after_exit(installed_app: &Path);   // sh -c 'while kill -0 $PID; do sleep 0.1; done; /usr/bin/open "$APP"' &

// linux.rs
pub fn self_update_root() -> Option<PathBuf>; // current_exe under <receipt.root>/versions/*/sigil, owned by us
pub fn install(staged_exe: &Path, root: &Path, version: &Version) -> io::Result<PathBuf>;
//   copy to versions/<v>/sigil (0755), atomically swap the `current` symlink, keep the running and previous versions, delete the rest
pub fn relaunch_after_exit(root: &Path);
//   when sigil.service's MainPID matches this process: `systemctl --user --no-block restart sigil.service`
//   otherwise: spawn <root>/current/sigil detached, then quit

// mod.rs — Shell glue
impl Shell {
    pub(crate) fn schedule_update_check(&mut self, after: Duration); // via Workers::spawn_after; the result comes back as an effect batch
    pub(crate) fn update_finished(&mut self, outcome: CheckOutcome); // advances Phase, republishes the sigil slot
    pub(crate) fn restart_to_update(&mut self, tx: &mut Tx);          // install, relaunch_after_exit, tx.quit()
}
```

The update and login items are root items in the shell's own `sigil` catalog slot, next to the streamer toggle.
Their actions use reserved payloads that `Shell::execute` intercepts, the same way `streamer::REVEAL` works, so `core`
doesn't change:

| Item | When shown | Payload | Behavior |
|------|-----------|---------|----------|
| Check for Updates | always (release builds) | `\0sigil/update/check` | manual check; HUD "Sigil v0.2.0 is up to date", "Downloading Sigil v0.3.0…", or the error |
| Restart to Update Sigil (v0.3.0) | `Phase::Staged` | `\0sigil/update/restart` | install, relaunch, quit |
| Download Sigil v0.3.0 | `Phase::Available` | `Effect::OpenUrl(notes_url)` | opens the release page |
| Turn Launch at Login On/Off | release builds with known status | `\0sigil/login` | macOS `rune::set_login_item`; Linux `systemctl --user enable/disable sigil.service` |

Publishing replaces the whole slot. One function builds the streamer, update, login and Quit Sigil items together.

Main entry (`shell/src/main.rs:98-117`): before `rune::is_headless()`, handle `--version` (print `sigil <v>` and
exit 0). No other new flags.

> On 2026-12-19, release-please replaced the manual stable run and `docs/releases/` notes.
> See [Releasing Sigil](../docs/releasing.md) for the current procedure.

Workflow contract (`release.yml`):

```text
on: push to main (channel=dev) | workflow_dispatch(channel: check|dev|stable)
plan          version (stable: Cargo version, untagged, docs/releases/<v>.md exists; dev: <Cargo version>-dev.<run>)
build-macos   macos-15 (arm64), no secrets: cargo build --locked --release; scripts/build-macos-app.sh
              → sigil-<v>-macos-arm64.zip (ditto, contains Sigil.app, ad-hoc signed)
build-linux   ubuntu-24.04 in debian:12 container, no secrets: scripts/build-linux.sh
              → sigil-<v>-linux-x64.tar.gz (contains sigil)
sign-publish  environment release, sparse checkout of .github/release only, never runs repo code:
              verify SHA256SUMS from build jobs; sign each artifact with SIGIL_UPDATE_SIGNING_KEY (openssl pkeyutl);
              write <channel>.json; channel=check stops here and uploads them as workflow artifacts
github        contents: write. stable: tag v<v>, gh release create with notes + artifacts + stable.json + SHA256SUMS.
              dev: move tag `dev`, replace all assets of the `dev` pre-release
```

### Project Layout
```text
.github/
├── workflows/
│   ├── ci.yml                    # new — PR/main checks
│   └── release.yml               # new — dev/check/stable releases
└── release/
    ├── plan.sh                   # new — version, channel, notes checks
    ├── sign.sh                   # new — Ed25519 signatures, SHA256SUMS
    ├── feed.sh                   # new — writes <channel>.json
    └── publish.sh                # new — tag + GitHub release (stable) or rolling dev release
packaging/macos/Info.plist        # new — bundle id com.mholtzscher.sigil, LSUIElement, LSMinimumSystemVersion 13.0
scripts/
├── build-macos-app.sh            # new — assemble, stamp version, codesign --sign -, ditto zip
└── build-linux.sh                # new — release build + tarball
install.sh                        # new — first install (macOS + Linux)
shell/
├── build.rs                      # new — rerun-if-env-changed=SIGIL_VERSION
├── Cargo.toml                    # modify — new deps: ed25519-dalek, sha2, semver, base64; serde_json as a direct dep
└── src/
    ├── main.rs                   # modify — --version; mod update; mod login
    ├── config.rs                 # modify — [updates] table
    ├── shell.rs                  # modify — Phase field, schedule first check in setup, install staged update on quit
    ├── effects.rs                # modify — intercept update/login payloads
    ├── streamer.rs               # modify — slot publishing includes update + login items
    ├── login.rs                  # new — launch-at-login toggle
    ├── os/macos.rs               # modify — renamex_np binding
    └── update/
        ├── mod.rs                # new — Phase, scheduling, Shell glue
        ├── feed.rs               # new — types, parse, select
        ├── verify.rs             # new — size, SHA-256, Ed25519
        ├── download.rs           # new — HTTP
        ├── stage.rs              # new — cache staging, bundle checks
        ├── receipt.rs            # new — install receipt
        ├── macos.rs              # new — bundle swap, relaunch
        ├── linux.rs              # new — versions/current, restart
        ├── release-key.bin       # new — 32-byte Ed25519 public key
        └── tests.rs / *_props.rs # new — feed/verify/select/stage/install tests
docs/releasing.md, docs/releases/0.1.0.md, README.md, THIRD_PARTY_NOTICES.md  # new
docs/design.md                    # modify — Releases and updates section
```

The updater lives in `shell`, the only crate that performs app-wide I/O. `core` and the plugins don't change.

### Acceptance Criteria
- [ ] **A1:** `sigil --version` prints `sigil <version>` and exits 0 in debug and release builds; a build with `SIGIL_VERSION=0.2.0-dev.7` reports that version.
- [ ] **A2:** `feed::parse` rejects a wrong schema, app or channel; unknown fields; non-HTTPS URLs or URLs on another host; bad hex or base64; and sizes over 256 MiB.
- [ ] **A3:** `feed::select` offers an update only when the feed's version is strictly greater, with `0.3.0-dev.5 < 0.3.0`; an equal or older version is `UpToDate`, so switching channels never downgrades.
- [ ] **A4:** `verify` accepts an artifact signed with the test key and rejects: one flipped byte, a wrong size, a wrong SHA-256, a signature made for another target or version, and a signature from another key.
- [ ] **A5:** a failed verification leaves nothing in the staging dir and sets `Phase` to `Failed`, with retries backing off.
- [ ] **A6:** macOS: when the receipt matches the running bundle, Restart to Update replaces `~/Applications/Sigil.app` with the staged bundle, the relaunched app reports the new version, and the old bundle is gone.
- [ ] **A7:** Linux: Restart to Update installs `versions/<v>/sigil`, switches `current`, keeps the previous version, and the restarted process reports the new version, both under the systemd unit and when started by hand.
- [ ] **A8:** without a receipt, or when the running executable isn't the receipted install, the app never writes to its install location and shows Download Sigil vX instead.
- [ ] **A9:** `[updates] channel = "dev"` reads the dev feed; `check = false` stops automatic checks while Check for Updates still works; invalid values produce a config error item and fall back to defaults.
- [ ] **A10:** debug builds, fixture and headless scenes, and `SIGIL_DISABLE_UPDATES=1` make no network request.
- [ ] **A11:** existing shell tests and tear properties pass; root search shows the update and login items, and the streamer item is still there.
- [ ] **A12:** `scripts/build-macos-app.sh` produces a zip whose `Sigil.app` passes `codesign --verify --deep --strict`, has `LSUIElement = true`, and shows no Dock icon when launched.
- [ ] **A13:** `ci.yml` passes on a PR: fmt, clippy `-D warnings`, workspace tests (Linux), `cargo check` + clippy (macOS).
- [ ] **A14:** a `check` run of `release.yml` builds both artifacts, signs them, and uploads `stable.json` and the artifacts as workflow artifacts without creating tags or releases; the signatures verify with the committed public key.
- [ ] **A15:** a push to `main` updates the `dev` pre-release with fresh artifacts and `dev.json`; a stable run tags `v<version>` and creates a release whose `stable.json` is served from `releases/latest/download/stable.json`.
- [ ] **A16:** `install.sh` on a clean macOS and a clean Linux machine installs the app, writes the receipt, starts the app, and refuses an artifact whose SHA-256 doesn't match the feed.
- [ ] **A17:** `docs/releasing.md` describes cutting a stable release and setting up the key; `README.md` has the install command; `docs/design.md` describes the updater contract.

### Validation plan
| Acceptance | Check | Expected | How to run | Prerequisites |
|------------|-------|----------|------------|---------------|
| A1 | `--version` flag | prints the version | `env -u RUSTUP_TOOLCHAIN cargo run -p sigil -- --version`, then again with `SIGIL_VERSION=0.2.0-dev.7` | none |
| A2–A5 | unit and tear property tests of parse/select/verify/stage, using a generated test keypair | all pass | `env -u RUSTUP_TOOLCHAIN cargo test -p sigil update` | none |
| A7, A8 | Linux install test in a temp-dir root with a fake receipt; restart path tested by running `current/sigil --version` | symlink switched, previous kept, no writes without a receipt | `cargo test -p sigil update::linux` plus a manual systemd run | Linux desktop for the manual part |
| A6, A12 | manual on a Mac: install 0.1.0 with the script, publish 0.1.1 with a dev run, restart from the root item | new version running, no Dock icon | manual | Apple Silicon Mac, public repo |
| A9–A11 | config unit tests; headless shell tests in the fixture scene | pass, no network | `env -u RUSTUP_TOOLCHAIN cargo test --workspace` | none |
| A13 | open the PR | CI green | GitHub | Actions enabled on the repo |
| A14 | `gh workflow run release.yml -f channel=check` | artifacts produced, signatures verify | GitHub; verify locally with `openssl pkeyutl -verify` | signing secret set |
| A15, A16 | first dev push and first stable run; install script on both OSes | feeds served, install works | GitHub + manual | repo public, secret set |
| A17 | read-through | accurate | review | none |
| all macOS code | cross-compile check from Linux | compiles, clippy clean | `env -u RUSTUP_TOOLCHAIN CARGO_TARGET_DIR=/tmp/opencode/sigil-mac-check cargo clippy -p sigil --target aarch64-apple-darwin -- -D warnings` | none |

A6, A12, A15 and A16 need a Mac, a public repo and the signing secret. They can't be run in this environment, so
they'll be reported as not run until you do them.

### Risks & Mitigations
| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Ad-hoc signing gives each release a new code identity, so macOS forgets the Accessibility grant and paste stops working after every update | certain | medium | Documented in the README. The existing "grant Accessibility" HUD reappears. Developer ID signing fixes it later. |
| A leaked signing key lets an attacker publish a malicious update | low | high | The key exists only in the `release` environment, used only by a job that never runs repository code (Hex's split). Key rotation is documented: ship a release that embeds the new key, signed by the old one. |
| Someone with access to the GitHub account edits the feed to force a downgrade | low | medium | The version is part of the signed message, and only strictly newer versions install. |
| The bundle swap fails midway and leaves no app | low | high | `renamex_np(RENAME_SWAP)` is atomic, and the old bundle is deleted only after the swap succeeds. |
| The Debian 12 container build differs from local builds (Rune needs Vulkan and Wayland libraries) | medium | medium | Install the same apt packages Rune's CI uses (`libxkbcommon-dev libwayland-dev libvulkan1 mesa-vulkan-drivers`) and run `--version` as a smoke test in the job. |
| The settings-window work still uncommitted in the main checkout also edits shell config code | medium | low | Keep the `[updates]` parsing additive; rebase before publishing. |

### Trade-offs Made
| Chose | Over | Because |
|-------|------|---------|
| GitHub Releases as feed and artifact host | Hex's release service | no infrastructure; works once the repo is public |
| Our Ed25519 signature on every artifact | Apple code signature checks | no Developer ID yet; works on both platforms |
| Reserved payloads in the shell slot | new `core::Effect` variants | `core` stays untouched |
| Custom bundling script (Hex's approach) | `rune bundle` | `rune bundle` can't set `LSUIElement` (`rune-cli/src/bundle/macos.rs:87-183`) |
| Systemd user unit for Linux autostart | Rune's XDG autostart | Rune writes the versioned `current_exe` path, which goes stale after an update |
| Self-update only for installs the script made | updating any copy | never overwrites a source build or a hand-placed copy |

### Open Questions
- [ ] Bundle identifier `com.mholtzscher.sigil` and display name `Sigil` → Owner: user. These defaults are used unless you change them.
- [ ] Generate the Ed25519 keypair and add `SIGIL_UPDATE_SIGNING_KEY` to a `release` environment → Owner: user, using the commands in `docs/releasing.md`. Only the public key is committed. Until you add it, tests use a throwaway key and `release-key.bin` is a placeholder to replace.
- [ ] Make the repository public before the first dev publish → Owner: user.

### Success Metrics
- After a push to `main`, an installed Mac is running the new dev build within one check interval (at most 10 min on the dev channel) plus one restart, with no manual download.
