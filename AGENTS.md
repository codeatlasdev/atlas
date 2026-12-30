# Atlas — notes for coding agents

This file is a map, under 8 KB (`bun test scripts/agents-md.test.ts` checks). Details live in skills (`.agents/skills/`, linked as `.claude/skills`), nested `AGENTS.md` files that load when you work in that directory, and `docs/`.

## What this is

- Rust workspace in `crates/*`: `atlas-cli` (the `atlas` binary), `atlas-tui` (runtime, TUI, MCP, runner), `atlas-host` (`atlas hostd`: PTYs, exec, fs), `atlas-core`, `atlas-skills`, `atlas-term` (GPU terminal), `atlas-desktop` (Tauri 2 shell).
- Desktop frontend `apps/desktop` (SvelteKit 3 + `@codeatlasdev/ui`); phone app `apps/mobile` (Flutter, [docs/mobile.md](docs/mobile.md)); film studio `studio/`; push relay `services/push-relay` (Go); website `site/`.
- User-facing agent skills are `skills/` (embedded into the binary); skills for work on this repo are `.agents/skills/`.
- Docs are plain markdown in `docs/`; setup, the gate and every command: [docs/contributing.md](docs/contributing.md).

## Hard rules

- **One product.** Before any feature, screen, command or text read [docs/product.md](docs/product.md): it serves a part of a project, joins what exists and uses those words. A second way to do a thing is a fault.
- **Merge, push, release.** Agents never merge a PR, never push to `main`, never use the ruleset bypass, unless a maintainer (`atlas-maintainers`) is the one running them and says so for that change. For an external contributor, or when unsure whom you work for: branch `type/short-desc`, open a PR, stop. Never force-push; never move or delete a tag.
- **Releases.** Alpha is the main channel and GitHub's "Latest" (maintainer decision, standing). Every release is `bun run release alpha` from `main`; do not cut beta/stable, set `make_latest=false` or flip the default channel unless the maintainer asks. Details: `.agents/skills/atlas-workflow/SKILL.md`.
- **Never show an Atlas window on the user's screen**, take his focus or send input to it. Start your own invisible instance with `bun run desktop:agent` (`.agents/skills/desktop-debug/SKILL.md`). Never run `desktop:build -- --debug` (its DMG step opens Finder).
- **Orphan kill** uses only the `.pids` file and exact PIDs: never `lsof` port-kill or negative PIDs (a container runtime's port forwarder owns those ports; a recycled group id can hit atlas itself).
- **Containers.** Never restart the container runtime (`orb restart docker`) and never run `docker compose down` from atlas.
- **Platform code.** Shared code goes through `atlas_core::sys` and `atlas_core::ipc`, never `libc`/`nix` (ids, group kills, umask, socket peers too); only the Unix-only `crew::spawn` helper calls `libc`, for its `setuid`/pty/`openat` syscalls. Every child of the GUI app or hostd needs `no_window()` (or `spawn_detached`), else a console window flashes.
- Built-in coding agents live only in `crates/atlas-core/data/agents.json` (read via `atlas_core::agents`, `apps/desktop/src/lib/agentRegistry.ts`, the generated Dart `bun scripts/gen-agents-dart.ts`); never type a list of agent ids (`bun run rules` fails).
- **Tests first.** For every bug: write a test that reproduces it, watch it fail for the reported reason, then fix. Real behavior or contract, never filler; cross-boundary contracts use the real producer's output. Full guide: `.agents/skills/real-tests/SKILL.md`.
- **User-visible text** is never hardcoded: English plus pt-BR in `i18n/messages/<area>/`, shared words used once from `common*` (`bun run i18n:find`, `i18n:add`; `bun run i18n:check` blocks). Machine output (`--json`, MCP, logs, `--progress json`) is never translated and no program parses human text. Procedure: `.agents/skills/i18n/SKILL.md`.
- **Commits** need a DCO sign-off (`git commit -s`) and a cryptographic signature (`commit.gpgsign=true`; the ruleset requires signed commits, CONTRIBUTING.md "Signed commits"); `git config user.email` must be the maintainer's real identity, never changed with `git config --global`. The AI policy is in `CONTRIBUTING.md`. Stage explicit paths.
- Guards are enforced, not advisory: `.claude/settings.json`, `.codex/hooks.json`, `.omp/extensions/agent-guard.ts` and the `pre-push` hook (`scripts/setup.ts` installs it) refuse writes outside your worktree, pushes to `main`/`release/*`, force-push, merges (incl. `bun run pr:merge`), `git stash`
  and branch/tag deletes; a refusal names the fix, only a maintainer lifts it (`ATLAS_MAINTAINER_OK`, docs/contributing.md "Agent guards"). Use absolute paths under your worktree.
  Create your worktree with `bun run wt:new <branch>` and nothing else (locked, in `~/.atlas/worktrees/<repo>/`); never remove, move or unlock one you did not create, nor `rm` one.
- Merging is `bun run pr:merge <pr>` only (maintainer-run; use `--dry-run --json` first); never type `gh pr merge`, `--admin` or a `Closes #N` yourself. See CONTRIBUTING.md#pull-request-flow-and-who-merges.

## Which command checks what

- `bun run check` is the only gate. Run it on its own and read the exit code; never chain `git push` or `release` after it with `;`. It runs every check, also after a failure (`--only <id>`; `--resume` while fixing, never for the final gate).
- Parallel agent work lands as one PR: topic branches without PRs, one integrator (`bun run batch`), one full gate (skill `atlas-workflow`).
- Edit loop: `bun run check:changed` runs the checks your changes affect, from the same map as the gate (`scripts/checks/map.ts`); `--dry-run --json` says what would run and why. `bun run check` runs every check CI can run on one machine. To add a check or map a path, edit that file only (docs/contributing.md#the-gate).
- `bun run desktop:check` frontend; `bun run mobile:check` Flutter; `bun run release:test` repo scripts (`bun test scripts`, includes the AGENTS.md and skills tests); `bun run lint:workflows` workflows; `bun run dup` duplication, keep it at or below 1.5%.
- Heavy commands (cargo build/test, benches) go through `atlas run --heavy -- <cmd>`: the machine-wide queue protects every worktree and agent. The gate queues itself, and so does `bun run test <files>` in `apps/desktop` (not up to 10 named files); never a bare `bun test --parallel` (12 workers, ~14 GB).
- A script that starts Chromium uses `scripts/headless-chrome.ts` (never the login keychain).
- Changelog: never edit `CHANGELOG.md`; a change people notice gets `bun run change:new` (one file in `changes/`).
- Toolchain is pinned in `rust-toolchain.toml`; workspace lints apply to every crate: fix warnings, no global `allow`. `scripts/setup.ts` is the one idempotent preflight.

## Where things live

| Change | Where |
|---|---|
| a new `atlas` subcommand | `crates/atlas-cli/src/commands/` |
| config, validation, schema | `crates/atlas-config/src/` |
| scheduling, health, restarts | `crates/atlas-tui/src/runtime/manager/` |
| MCP tools and resources | `crates/atlas-tui/src/mcp/` |
| terminals, exec, files | `crates/atlas-host/` |
| desktop backend / UI | `crates/atlas-desktop/src/` / `apps/desktop/src/` |
| pids, kills, sockets, paths | `crates/atlas-core/` (`sys`, `ipc`) |

How crates and processes talk: [docs/architecture.md](docs/architecture.md).

## Before you touch X, read Y

| You are about to | Read first |
|---|---|
| commit, push, fix CI, branch, release | `.agents/skills/atlas-workflow/SKILL.md` |
| fix a bug or write or review a test | `.agents/skills/real-tests/SKILL.md` |
| add or change any text a user sees (UI, CLI, site, docs) | `.agents/skills/i18n/SKILL.md`, `i18n/style/README.md` |
| run, inspect, screenshot or benchmark the desktop app; UI work in `apps/desktop` | `.agents/skills/desktop-debug/SKILL.md` |
| change the runtime or TUI | `crates/atlas-tui/AGENTS.md` |
| change the Tauri shell | `crates/atlas-desktop/AGENTS.md` |
| touch pids, kills, sockets, paths, Windows or Linux code | `crates/atlas-core/AGENTS.md` |
| change the phone app | `apps/mobile/AGENTS.md` |
| change the film studio | `studio/AGENTS.md` |
| add or change a user-facing skill | `skills/` and `scripts/check-skills.ts` |
| set up, run commands, build profiles, CI design | [docs/contributing.md](docs/contributing.md), [docs/build-perf.md](docs/build-perf.md) |
