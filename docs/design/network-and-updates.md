# HTTPS, verification, and updates

Back to [Design contract](../design.md). For CI/release publishing mechanics, see [releasing.md](../releasing.md). For paused Linux update restart behavior, see [linux.md](linux.md).

## HTTPS

- **TLS 1.3 only**: All network traffic uses HTTPS with TLS 1.3 only. Servers offering only TLS 1.2 fail to connect; there is no fallback and no cleartext path.
- **Root trust**: The live layer supplies pinned Mozilla root bytes (`assets/roots.pem`, verified against `https/roots.blood`) and fails closed when roots are missing. Peer, hostname, and dates are verified before any request body flows.
- **Request safety**: Validates URLs and headers before dialing. Never redirects an authenticated request, never sends a secret to another origin, and never downgrades to HTTP. Revalidates every allowed redirect. Reads headers before the bounded body, preserves status and rate-limit flags on read failure, and closes every response. HTTP errors are responses, not transport failures.
- **Cancellation**: `UpdateTransport.stop()` cancels only updates and rejects later update requests. Unavailable and fake test implementations do so without network I/O.
- **Candidate status**: The live TLS client is a development candidate (stock Blood warns against production use of its TLS stack, so Sigil keeps it behind a separate production review). Development and fixture paths stay offline.

### Transport limits

| Traffic class | Timeout | Redirects | Body / size limit | Extra rules |
| --- | --- | --- | --- | --- |
| Provider requests | Caller-defined | Caller policy (never if authenticated) | Caller limit (up to 25 MiB) | HTTP errors returned as responses |
| Favicons | 5 s | None | Icons ≤ 256 KiB; HTML head ≤ 256 KiB | Same-origin only |
| Update feeds | 30 s | Up to 5 | Body ≤ 1 MiB; ETag ≤ 8 KiB | Skip body on HTTP 304 / 404 |
| Update artifacts | 30 s connect / 600 s total | Up to 5 | 1 B to 256 MiB (exact expected size) | Require HTTP 200 |

## Update verification

- Update downloads verify strictly in order:
  1. **Exact size**
  2. **SHA-256** (hashes a borrowed regular file from offset 0 without moving the caller's cursor; rejects mid-hash size changes)
  3. **Strict detached Ed25519 signature** over the unchanged `sigil.update.v1` payload under the fixed public key (`packaging/release-key.bin`)
- A failed check never stages a download.
- Hashing and signature verification live in `host/` using Blood's `std.crypto` (`sha256_file`, `sha256_bytes`, strict `verify_ed25519`). No signing, key embedding, or update policy lives in those host functions.

## Updates and installs

- **Version source**: `app/build_identity.blood`. `sigil --version` prints the version before the app starts.
- **Check schedule**: Starts **10 seconds** after launch, then repeats hourly on `stable` and every **10 minutes** on `dev`. Feed 404 means no release exists yet. Failures retry after 1 minute, doubling up to 1 hour. `check = false` in `[updates]` disables automatic checks while keeping manual checks available. Debug builds, fixtures, headless scenes, and `SIGIL_DISABLE_UPDATES=1` skip all checks.
- **Staged offers & restart**: A failed check or download preserves the last offer. Starting a restart consumes the staged offer, so a failed restart does not restore it and reschedules a fresh fetch instead.
- **macOS install & self-update**:
  - Script installs prefer a writable, free `/Applications/Sigil.app`, otherwise `~/Applications/Sigil.app`. Never prompts for admin rights and never knowingly overwrites an unrelated app.
  - Updates are per-account: Sigil self-updates only when its path matches the account's install receipt, staying at that path.
  - Rerunning the installer may migrate a validated, receipt-backed `~/Applications/Sigil.app` to `/Applications/Sigil.app` without duplicates or overwrites, preserving settings, updating the receipt, restoring Launch at Login if enabled, and rolling back on failure. Older downloads install in place; other copies point to the release page.
- **Staged root item**: When updates are enabled and an update is staged, `"Restart to Update Sigil (vX)"` is pinned once above recent items on an empty/whitespace query (default selection unless a meeting appears above it). Typing removes the pin. Carries `Important` attention (which does not affect pinning or default selection).
- **Updates settings page**: Shown on every build after Hotkeys. Displays installed version, release channel (Stable or Dev), and automatic-check toggle (applied live on save and reload). Switching channels drops any existing/staged offer, clears ETag, stops in-flight checks from publishing, and resumes automatic checks after 10 seconds if enabled. Channel, streamer, and launch-at-login controls share one catalog slot; disabling updates leaves login controls available.
