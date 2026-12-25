# Roadmap

A short, honest list. It is a direction, not a promise; dates are not committed. Discuss it, or vote with a reaction, on the related [issue](https://github.com/codeatlasdev/atlas/issues).

## Now

- **Open the project up**: public repository, CI on every pull request, DCO, contributor docs.
- **Release trust**: Developer ID signing and notarization for `Atlas.app` and the CLI (built into the release workflow, on once the repository secrets exist; ad-hoc until then), build provenance attestations, an independent signature for updates.
- **Stability of the public surfaces**: the [versioning and channels policy](docs/versioning.md) and the [deprecation policy](docs/deprecation.md) are written; what is left is the tests that fail on an unintended break (the criteria are in the versioning policy).

## Next

- **More platforms**: releases ship the CLI and Atlas Desktop for macOS on Apple silicon, Linux x86_64 and Windows x64. Intel Macs and Atlas Desktop on Linux ARM are not there yet (the Linux ARM release has the CLI only).
- **Homebrew** formula and cask next to the install script.
- **Changelog automation** from conventional commits.

## Later / ideas

- A non-TUI `atlas-runtime` crate split out of `atlas-tui`, so the desktop does not depend on the terminal UI crate.
- One shared text/log module (ANSI stripping, level detection, link finding) between the TUI and the desktop, instead of parallel Rust and TypeScript copies. Today both sides are checked against one shared fixture (`testdata/log-levels.json`) so they cannot silently drift.
- Narrower `pub` surface per crate (facade modules), consistent test layout.
- SBOM per release, coverage tooling.

## Structure follow-ups (mechanical)

Splitting the largest files, behavior unchanged and test counts kept: `tui/app/logview.rs`, `runner.rs`, `tui/app/update.rs`, `runtime/logs.rs`, `atlas-host/src/pty.rs`, `atlas-desktop/src/term.rs`, `atlas-term/src/vt.rs`, `Logs.svelte`.

## Not planned

Hosted services, accounts or telemetry. Atlas stays local-first (see [PRIVACY.md](PRIVACY.md)).
