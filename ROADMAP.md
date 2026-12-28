# Roadmap

A short, honest list. It is a direction, not a promise; dates are not committed. Discuss it, or vote with a reaction, on the related [issue](https://github.com/codeatlasdev/atlas/issues).

## Now

- **1.5.0-alpha.33**: a live chat for the coding agents of a project and for the crew, the interface problems found in alpha.32, and screens that are easier to read ([milestone](https://github.com/codeatlasdev/atlas/milestone/15)).
- **1.5.0-alpha.34**: finish and prove what already ships: bugs first, then the crew proven on a real server, then what reaches people. The order is in [#1522](https://github.com/codeatlasdev/atlas/issues/1522).
- **Ship every day**: a release prepared from a green main and published when a maintainer signs.
- **Stability of the public surfaces**: the [versioning and channels policy](docs/versioning.md) and the [deprecation policy](docs/deprecation.md) are written; what is left is the tests that fail on an unintended break.

## Next

Each line is a milestone on GitHub.

- **atlas work**: one work pipeline per repository for people and parallel agents, and disk and worktree hygiene.
- **Atlas Crew autonomous organizations**: teams, goals, memory, routing and more control over what a crewmate may do.
- **Desktop worktrees, review and agents**: multi-repository work, fan-out, history, reviews and sandboxes.
- **Deploy**: ship only what changed; status, history and rollback in the app and on the phone.
- **Named URLs and agent-first `atlas dev`**.
- **Native GPU terminal on Windows and Linux**.
- **Desktop on Linux and Windows**.
- **More platforms**: Intel Macs and Atlas Desktop on Linux ARM; a Homebrew formula and cask.

## Later / ideas

- A non-TUI `atlas-runtime` crate split out of `atlas-tui`.
- One shared text and log module between the TUI and the desktop.
- Narrower `pub` surface per crate, consistent test layout, coverage tooling.

## Not planned

Hosted services, accounts or telemetry. Atlas stays local-first (see [PRIVACY.md](PRIVACY.md)).
