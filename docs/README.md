# Sigil documentation

Sigil is a keyboard-driven launcher written in Blood. Documentation is split into two areas:

- **[`design/`](design/)** — **Design contract**: what Sigil does, package boundaries, and behavioral invariants (deviations need approval).
- **[`guides/`](guides/)** — **Contributor guides**: how to test, capture UI screenshots, add plugins, and ship releases.

## Design contract

Read the spec for the area you change before writing code:

| Area | Document |
| --- | --- |
| Product summary, package boundaries, core types | [`design/architecture.md`](design/architecture.md) |
| Search, frecency, privacy / streamer mode, dates | [`design/search-and-privacy.md`](design/search-and-privacy.md) |
| Shell panel, views, Settings, Keychain, themes, icons | [`design/shell-and-settings.md`](design/shell-and-settings.md) |
| All 11 built-in plugins & encrypted messages | [`design/plugins.md`](design/plugins.md) |
| HTTPS / TLS 1.3, update verification, auto-updates | [`design/network-and-updates.md`](design/network-and-updates.md) |
| Retained (paused) Linux behavior | [`design/linux.md`](design/linux.md) |

## Contributor guides

| Topic | Document |
| --- | --- |
| Unit, seeded property/model tests & failure-proof checks | [`guides/testing.md`](guides/testing.md) |
| Fixture screenshots for UI PRs & live-test exception | [`guides/ui-screenshots.md`](guides/ui-screenshots.md) |
| Wiring a new built-in plugin | [`guides/adding-a-plugin.md`](guides/adding-a-plugin.md) |
| Dev/Stable releases, GitHub setup & local staging | [`guides/releasing.md`](guides/releasing.md) |
