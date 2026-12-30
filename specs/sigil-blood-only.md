# RFC: Sigil without Rust

**Author:** OpenCode

**Status:** In review. The migration decisions are approved. The search limits and date changes below are proposals, not implemented behavior.

**Created:** 2026-12-30

**Baseline:** [PR #69 at 4a7e154](https://github.com/mholtzscher/sigil/tree/4a7e154c7b06830684140dcfd6369220a9809c31)

> Note: This RFC is historical, and its `native/` paths describe the original migration. The current workspace is at the repository root; see [Building from source](../README.md#building-from-source) in the README.

## Summary

Keep the Blood launcher in `native/`. Remove the other launcher, replace the remaining Rust libraries and tests, and build both packages without Cargo or rustc. Use stock Blood 0.0.28. Keep all 11 plugins, Settings, 13 themes and eight celebration effects.

### What changes for you

| Feature | Proposed behavior |
|---|---|
| Search | Switchblade scores text. Results can reorder. A literal substring still matches anywhere, but a fuzzy abbreviation may miss past byte 64 of a name or when the term exceeds 32 bytes. Sigil still decides how history and suggestions affect rank. |
| HTTPS | TLS 1.3 only. A TLS 1.2-only provider, favicon or update server fails to connect. No fallback. |
| Timestamp converter and date previews | Use [Blood's standard time functions](https://github.com/anomalyco/blood/blob/v0.0.28/std/time.blood). Dates outside its nanosecond range (roughly 1677–2262) are unavailable. `2016-12-31T23:59:60Z` becomes `2017-01-01T00:00:00Z`. Fractional seconds can lose trailing zeros, not precision. |
| Quicklinks | Default date and time templates still work. Custom formats use the supported list below. A template using an unsupported directive such as `%Z` or `%V` needs an edit. Show a validation error and leave its saved text intact. |
| Releases | No automatic publication from the proposed tree. Existing installs and live feeds stay untouched. |

The date changes avoid rebuilding Chrono and Jiff in Blood. The search limits avoid maintaining a second fuzzy algorithm. No change to stored data, privacy settings, message encryption or update verification is intended.

## Motivation

At the baseline, `git ls-files '*.rs'` lists 249 files. Removing Rune and its libraries removes 209. Another 27 run tests, and 13 build eight libraries and an asset generator for Blood. The old shell also owns the artwork, version and public update key.

Move those resources first. Replace only what the Blood application still uses. Do not port obsolete Rune internals, move the entire workspace to the root or create a legacy migration path.

## Detailed design

### Boundary

Blood owns all Sigil behavior and tests. Keep narrow C and Objective-C bindings for platform and library calls, shaders and build scripts. Allow one Go binding to the reference age library if no supported C interface exists. No Rust source, Rust tooling requirements or precompiled Sigil Rust libraries remain.

Use Metal on Apple Silicon macOS 15 or newer. Keep Debian 12 x64 staging with Blood's pinned external `wgpu-native` v29. That graphics dependency contains Rust. No Sigil build step compiles Rust. No Windows work is required.

### Types and interfaces

Signature diffs below omit bodies. Keep existing types unless removing the Rust boundary makes them unnecessary.

#### Search (D2)

Adapt only [Switchblade's MIT-licensed text matcher](https://github.com/anomalyco/switchblade/blob/63addd12b6861b5e75c6711b297fe5cae9e29952/src/search/matcher.blood) and the helpers it calls. Credit the pinned revision and license. Do not import its catalog, ranking system or UI.

```diff
diff --git a/native/core/matcher.blood b/native/core/matcher.blood
@@
-pub shareable extern service Nucleo {
-    fn score(query: [u8], text: [u8]) -> i64 = "sigil_nucleo_score";
-}
+pub fn match_score(query: str, text: str) -> Option<i64>
```

Return `.None` for a miss, `.Some(0)` for a blank query and a positive score otherwise. Match contiguous text first, then acronyms and tight fuzzy matches. Keep full-length substring search, case folding, accent handling and multi-term search. Do not split UTF-8 characters. Scale the text score once so history can still break near ties.

Use the function directly in core and plugin pickers. Remove `Nucleo` from callers, workers and tests. Keep half-weight keywords, suggestion priority, the 1.85 affinity threshold, existing boost caps, typo rescue, deterministic ties and deduplication by `ItemRef`. No target for exact Nucleo scores.

#### Dates (D3)

```diff
diff --git a/native/plugins/devtools/timestamp.blood b/native/plugins/devtools/timestamp.blood
@@
-priv fn parse_rfc3339(s: str) -> Option<Instant> needs { Chrono } {
+priv fn parse_rfc3339(s: str) -> Option<std.time.Timestamp> {
diff --git a/native/plugins/quicklinks/dates.blood b/native/plugins/quicklinks/dates.blood
@@
-priv fn format_time(fmt: str, wall_ns: i64, local: bool) -> Option<str> needs { Jiff } {
+priv fn format_time(fmt: str, wall_ns: i64, local: bool) -> Option<str> needs { std.sys.Clock } {
```

Replace the private seconds-and-nanoseconds pair with `std.time.Timestamp`. Check unit conversions for overflow. Use the same range check for clipboard suggestions and date previews. Keep Unix seconds, milliseconds, negative values and the space separator. Use `Clock.zone_offset` at the requested instant. If the clock fails, report the existing local-zone error rather than assuming UTC.

Use `std.time.format_civil` for `%Y %y %m %d %e %H %M %S %N %a %A %b %B %F %T %%`. Keep `%z` and `%:z` using the same numeric offset. Reject other directives and trailing `%` before formatting because Blood would print them literally. Validate syntax without a clock in `template.blood`. Only expansion needs local time. Keep the 1 MiB output cap.

#### HTTPS (D4)

Keep the six provider-facing functions and the existing `Transport`, `UpdateTransport`, `Raw`, `FeedRaw` and recording fake. Replace the foreign call inside the live layers. No new request hierarchy. Move shutdown to the existing update service:

```diff
diff --git a/native/https/client.blood b/native/https/client.blood
@@
 pub service UpdateTransport {
     fn feed(url: [u8], user_agent: [u8], etag: [u8]) -> FeedRaw;
     fn download(url: [u8], user_agent: [u8], expected_size: u64) -> Raw;
+    fn stop() -> ();
 }
```

Bind `http.Client.Reactor`, `http.tls.Live` and [tls.awslc](https://github.com/anomalyco/blood/blob/v0.0.28/pkg/tls/awslc/README.md) in the staged candidate's live path. Supply pinned Mozilla PEM bytes through `std.sys.TlsRoots`. Verify the peer, hostname and dates. Missing roots fail closed. Keep development and fixture paths offline. [Blood warns against production use](https://github.com/anomalyco/blood/blob/v0.0.28/pkg/http/README.md). Keep this candidate development-only pending a separate review.

Validate URLs and headers before dialing. Never redirect authenticated requests, send secrets to another origin or downgrade to HTTP. Revalidate each allowed redirect. Use `Client.open` to read headers before the bounded body. Preserve status and rate flags on read failure. Close every response.

| Operation | Limits and outcomes |
|---|---|
| Provider | Caller limit up to 25 MiB. Keep existing timeouts and redirect policy. HTTP errors are responses. |
| Favicon | Five seconds, no redirects. Reject icons over 256 KiB. Return only that prefix for HTML. |
| Feed | 30 seconds, five redirects, 1 MiB body, 8 KiB ETag. Skip bodies on 304 and 404. |
| Artifact | 30 seconds to connect, 600 seconds total, five redirects. Require HTTP 200 and exactly the expected 1–268,435,456 bytes. |

`stop()` cancels only updates and rejects later update requests. The unavailable implementation and both test fakes implement `stop()` without network I/O. Prove streaming, cancellation and address-family support before removing `ureq`. If the pinned client cannot meet the contract, stop rather than adding a second networking stack.

#### Verification and encrypted messages (D5)

Keep `DigestNative` and the five `Age` calls. Replace their implementations without changing callers.

- Use a pinned libsodium build for streaming SHA-256 and strict detached Ed25519 verification. Hash borrowed regular files from offset zero without changing the cursor. Reject size changes. Keep the existing target and receipt checks. Verify size, SHA-256 and then the Ed25519 signature over the unchanged `sigil.update.v1` payload under the fixed public key. Never stage a failed download.
- Use [the reference age library](https://github.com/FiloSottile/age) with `agessh` and armor in process. If required, build a pinned Go C archive that translates only buffers and errors. No CLI, paths, vault access or policy in the binding. Keep SSH RSA and Ed25519, fingerprint deduplication, existing size and recipient caps and distinct missing and wrong passphrase errors.
- Preflight armor before accessing keys. Decrypt only on explicit action. Borrow buffers for one call, wipe owned secrets and failed output, and review runtime copies. Never pass secrets through arguments, files, environment or logs. Do not implement cryptography in Sigil.

#### Processes and credentials (D6)

Keep `scan() -> Result<Vec<Row>, str>` and `live_check(pid: u32) -> LiveCheck`. Use Blood with Linux procfs and a narrow macOS `libproc` and `sysctl` binding. Exclude self, dead and foreign processes. Check ownership before reading arguments. Never display or copy the command line. Recheck ownership and start time before signaling a PID.

Replace Linux keyring with `libsecret` behind `Keychain.get/set/delete`. Preserve the Secret Service attributes, `sigil` service, account allowlist, byte limits and missing-versus-unavailable results. Leave the macOS Keychain binding alone.

### Project layout

Keep the current packages. Each change includes its existing callers, tests and package declarations.

```text
.
├── native/
│   ├── workspace.blood, package.lock   modify D1  Blood 0.0.28
│   ├── core/                          modify D2  matcher and ranking
│   ├── plugins/                       modify D2,D3,D6  pickers, dates, processes
│   │   └── processes/mac.c            new D6  macOS process facts
│   ├── https/                         modify D4  live client and shutdown
│   ├── host/
│   │   ├── digest.c                   new D5  libsodium and descriptor calls
│   │   └── linux/keychain.c           new D6  Secret Service calls
│   ├── message/age/                   replace D5  reference library binding
│   ├── shell/                         modify D1–D8  wiring, identity and driver tests
│   ├── assets/                        move D7  artwork, shader sources and licenses
│   │   ├── generated/                 new D7  RGBA, emoji JSON, WGSL and Metal text
│   │   ├── manifest.json              new D7  hashes and provenance
│   │   └── roots.pem                  new D4  Mozilla roots
│   ├── packaging/release-key.bin      move D7  unchanged public key
│   └── scripts/                       modify D1,D5,D7,D9  preparation and staging
├── .github/                           modify D9  CI and check-only candidate builds
├── AGENTS.md, README.md, docs/         modify D8,D9  contributor and release instructions
└── THIRD_PARTY_NOTICES.md             modify D2–D7  licenses and source revisions
```

D9 removes the obsolete root `core/`, `message/`, `model/`, `plugins/`, `shell/`, `packaging/` and `scripts/` trees after extraction. Delete each native Rust crate when its replacement passes. Remove all Cargo metadata and `rust-toolchain.toml`.

## Alternatives considered

| Alternative | Why not use it? |
|---|---|
| Keep Rust libraries as binaries | Hides a second Sigil implementation and leaves no Rust-free way to rebuild it. |
| Reproduce every Nucleo, Chrono and Jiff behavior | Adds custom matching and calendar code for differences listed above. |
| Write a new test runner or regenerate all artwork on every build | Blood already has test tools. The app consumes asset data, not the generator. |

## Migration and rollout

First run the existing suites on unmodified `4a7e154` with Blood 0.0.26 in isolation. Follow `AGENTS.md` and `.github/workflows/ci.yml`, prefixing Cargo commands with `env -u RUSTUP_TOOLCHAIN`. Save synthetic fixtures, hashes, actual test verdicts and failures outside the repo. Never use personal data.

D1 must compile before parallel replacements start. D7 can start from the original asset outputs. Keep the old code only until its checks pass. Each row identifies the change, its prerequisites and the evidence required before removal.

| ID | Work | Requires | Acceptance check | Size |
|---|---|---|---|---|
| D1 | Upgrade workspace and CI | Baseline | Verify compiler archive hashes. Apply 0.0.27 and 0.0.28 upgrade notes in order. Run frozen checks and compare fixture scenes before feature edits. | L |
| D2 | Replace Nucleo | D1 | Test `fb` against `FooBar`, `cafe` against composed and decomposed `Café`, long substrings, reordered terms, history and sensitive results. Report rank changes for all 54 baseline queries and compare release latency. | L |
| D3 | Remove Chrono and Jiff | D1 | Test the examples above, negative milliseconds, overflow, DST, default templates and unsupported directives. Confirm failed validation preserves the saved template. | M |
| D4 | Replace `ureq` | D1 | With isolated TLS fixtures, require TLS 1.3 success, TLS 1.2 rejection, bad certificate and hostname rejection, both address families, redirect safety, exact and oversized bodies, partial reads and cancellation. | XL |
| D5 | Replace digest and age | D1 | Cross-decrypt synthetic messages both ways for both key types and passphrase states. Test corrupt and oversized inputs, digest vectors, cursor preservation, strict signature rejection, stale receipts and byte-identical synthetic rollback. | XL |
| D6 | Replace sysinfo and Linux keyring | D1 | Use synthetic snapshots for PID reuse, listeners and ownership changes. Read, replace and delete fixture credentials with a fake Secret Service. Never signal a real process or use the real vault. | L |
| D7 | Retire `native/icons` and move identity | Baseline | Compare every output with the original generator. Preserve editable sources, licenses and hashes. Reject stale outputs. Document Rust-free asset updates. Compare public key bytes and staged `--version` against `native/shell/build_identity.blood`, the new default version source. | L |
| D8 | Port applicable properties and models | D1, finish after D2–D7 | Run the checks below against the actual Blood handlers. | XL |
| D9 | Delete old trees and verify packages | D2–D8 | Pass clean builds and package checks below. A simulated push must not publish or submit to Apple. | L |

M means 1–3 hours, L means 1–2 engineering days and XL means more than two. Estimate 3–5 engineer-weeks of effort, low confidence. Reassess after the TLS, age and replay checks. This is not a delivery date.

### D8: Reuse the fixture driver

Account for the 358 `tear_pbt::test` annotations and three models in `model/src/main.rs` in review evidence. Group by behavior. Cite existing Blood coverage, add missing checks or identify the removed Rune-only behavior. Do not reproduce the Rust suite line for line.

Use `verify` and seeded Blood tests beside the code. Drive the existing `DriverInput` and `DriverOutput` handlers with a marked synthetic home and virtual time. Cover registry replacement, app rescans, reordered replies, failures and exactly-once activation. Keep native integration separate from VM simulation. Use a pinned prebuilt runner only if Blood cannot exercise a required interleaving. No new standalone host by default.

Run 1,000 cases per migrated property and 200 runs per retained model. Plant faults only in disposable copies. Confirm a minimized failure and replay it. Record the verified commands in `AGENTS.md` and CI. A skipped test or zero trials is not a pass.

### D9: Verify the actual packages

From clean checkouts without Rust tools or old build outputs, fetch pinned dependencies and prepare permitted bindings. In `native/`, with `$OUT` pointing to an empty absolute directory, run:

```sh
blood --version
blood pkg fetch
blood --frozen check
blood --frozen lint
blood build --frozen --release sigil.main -o "$OUT/sigil"
blood build --frozen --release sigil.driver.main -o "$OUT/sigil-driver"
blood test --frozen --engine native --all-reaching --timeout 60
```

Require 0.0.28, no lockfile drift and no tracked Rust sources, Cargo metadata or Rust build steps. Inspect linked libraries and package contents. Run `native/scripts/stage-macos.sh "$OUT/mac"` on macOS and `native/scripts/stage-linux.sh "$OUT/linux"` on Debian 12 x64. Check ad hoc signing, resource allowlists, Linux ABI, graphics linkage and checksums.

Compare synthetic launcher and Settings scenes, including narrow layouts. Exercise all plugins, themes and effects. Check focus, shortcuts, stale replies, protected editors and opt-in Calendar against [the design contract](../docs/design.md). Verify synthetic TOML, JSON and SQLite v1 round trips. Sensitive items never record history. Incognito entries stay in memory. Simulate a focus or revision change and require paste to cancel, never to fall back to a global paste. Use fixture data only. Report any unrun checks explicitly.

Remove automatic publication and obsolete release-please jobs. Open one follow-up PR against `feat/shell-native-blood` while #69 is open. If it merges first, compare against `main`. No merge, installation, Apple submission, publication or feed change. Roll back a failed slice in source, not in the user's installation.

## Open questions

The date and search limits at the top require spec approval. D4 owns proof of cancellable TLS streaming, D5 owns secure library integration and D8 owns replay. If one fails, report the specific gap before adding infrastructure or dropping another feature.
