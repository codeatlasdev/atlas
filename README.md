<p align="center">
  <img src="assets/app-icon.svg" width="128" height="128" alt="Atlas">
</p>

<h1 align="center">Atlas</h1>

<p align="center">
  <strong>Every coding agent gets its own running environment.</strong>
</p>

Atlas starts your project's services once per git worktree, so each agent tests against its own running app: its own ports, services started in order, health checks, and logs and restart that the agent reaches over MCP. It is for developers whose repository has more than one service and who run two or more coding agents at once.

> [!WARNING]
> **Atlas is in alpha.** It works and we use it every day, but expect bugs and breaking changes between releases. Please [open an issue](https://github.com/codeatlasdev/atlas/issues/new) when something breaks. Releases come in Stable, Beta and Alpha channels: see [docs/versioning.md](docs/versioning.md).

<p align="center">
  <a href="#contributing-security-license"><img alt="license" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square"></a>
  <img alt="built with rust" src="https://img.shields.io/badge/built%20with-rust-orange?style=flat-square">
  <img alt="platform" src="https://img.shields.io/badge/macOS%20%7C%20Linux%20%7C%20Windows-Apple%20silicon%20%7C%20x86__64-lightgrey?style=flat-square">
  <img alt="mcp" src="https://img.shields.io/badge/MCP-2025--11--25-black?style=flat-square">
  <a href="CODE_OF_CONDUCT.md"><img alt="Contributor Covenant 3.0" src="https://img.shields.io/badge/Contributor%20Covenant-3.0-4baaaa?style=flat-square"></a>
</p>

<p align="center">
  <a href="https://atlas.codeatlas.com.br">website</a> ·
  <a href="docs/introduction.md">docs</a> ·
  <a href="CHANGELOG.md">changelog</a> ·
  <a href="CONTRIBUTING.md">contributing</a>
</p>

## two worktrees, both running

```text
$ atlas dev --status        # in myapp/                 $ atlas dev --status        # in myapp-fix/
SERVICE   STATE     PORT                                SERVICE   STATE     PORT
db        running   20622                               db        running   20449
api       running   22532                               api       running   29693
web       running   20410                               web       running   24583
```

Status columns from a run of two worktrees of a three-service sample (`db` is a stand-in listener, not a database), 2026-12-23. <!-- recording slot: the 60-second take in docs/demo-front-door.md -->

## from nothing to two agents

```bash
curl -fsSL https://atlas.codeatlas.com.br/install.sh | sh   # macOS and Linux; open a new shell after it
atlas setup claude-code --apply                              # once per machine; also: codex, omp

cd your-repo
atlas init                                                   # writes atlas.yaml from what it finds
git add atlas.yaml && git commit -m "Add atlas.yaml"         # a worktree only has committed files

git worktree add ../your-repo-fix -b fix
cd ../your-repo-fix && claude                                # ask: "start the stack and give me the URLs"
```

The agent calls `atlas_up`, gets the state and address of every service, reads logs with `atlas_logs` and restarts one with `atlas_restart_service`. Open a second agent in the main checkout or another worktree: it gets a second stack.

`atlas init` writes `port: auto` for workspace packages whose script names no port, and Atlas leases each checkout its own number. It does not guess start order or health, so add them:

```yaml
services:
  api:
    command: bun run dev
    port: auto
    health: http://localhost:${self.port}/health   # ready means this answers 2xx or 3xx
    restart: on_failure                            # without it a crash stays down
  web:
    command: bun run dev
    port: auto
    env: { API_URL: "${api.url}" }                 # this checkout's api, never another's
    depends_on: { api: healthy }
```

## limits

- **A database is not copied for you.** A compose file under `infra:` publishes the same port from every checkout (the second one is marked failed), and compose names the project after the file's folder, so a compose file in a subfolder is one shared database for all worktrees. A database of its own per worktree takes a few lines: run it as a service with `port: auto` ([how](docs/worktree-environments.md#a-database-per-worktree)).
- **Fixed ports collide** between worktrees you make with `git worktree add`. Use `port: auto`. Worktrees made by Atlas Desktop or the phone app get a port offset instead. A number written inside a command does not move either way: write `${self.port}`.
- **Untracked files are not in a new worktree** (`.env`, local config). Atlas-made worktrees can link them (`worktree.shared`); with plain git, copy them.
- **A worktree is not a sandbox.** Every stack runs on your machine, with your user, network and containers.
- **Alpha.** Expect bugs and breaking changes.

Everything behind these lines: [one environment per worktree](docs/worktree-environments.md). Other tools that run agents in worktrees, and what each does about services: [comparison](docs/comparison.md).

## install

```bash
curl -fsSL https://atlas.codeatlas.com.br/install.sh | sh
```

Downloads the newest release of the default update channel (the newest alpha while Atlas is in alpha; [pick another](docs/installation.md#install-a-beta-or-alpha)), verifies its SHA-256, puts `atlas` in `~/.atlas/bin` and wires your `PATH` and the bundled agent skills. Needs only `curl`: no GitHub login, no `sudo`. Prefer a `.dmg`? Grab it from the [latest release](https://github.com/codeatlasdev/atlas/releases/latest). Want the installer to also offer agent setup (omp, Claude Code, Codex)? Use [`scripts/bootstrap.sh`](scripts/bootstrap.sh). Manual install, building from source and uninstalling → [docs/installation.md](docs/installation.md).

```bash
atlas update    # checks every 6h; `atlas dev` offers to update before starting (Y/n)
atlas desktop   # installs and opens Atlas Desktop (macOS on Apple silicon, Linux x86_64, Windows x64)
```

On Windows, in PowerShell: `irm https://atlas.codeatlas.com.br/install.ps1 | iex` ([what differs on Windows](docs/installation.md#windows)).

Atlas is for everyone; it ships platform by platform. Available now: macOS on Apple silicon, Linux x86_64, with [.deb, .rpm, Arch (`pacman -U`) and AppImage packages](docs/installation.md#linux-packages) on every release, and Windows 10/11 on x64. Coming soon: Intel Macs and Linux on ARM (see the [download page](https://atlas.codeatlas.com.br/download/)). Details in the [FAQ](docs/faq.md).

## everything else

### run modes

| command | what it does |
|---|---|
| `atlas dev web` / `atlas dev --profile backend` | start only those services + what they `depends_on` (`--no-deps` skips that); the rest show `off` and start by hand |
| `atlas dev --detach` | start the services in a background runner and return; `atlas dev` attaches the TUI (`D` detaches, services keep running), `atlas down` stops it |
| `atlas dev --headless` | no TUI, logs to stdout, still serves MCP control (attachable too) |
| `atlas dev --ci` | boots, waits for stable, prints JSON, exits 0/1 |
| `atlas dev --status` | is it running (and `mode: runner\|tui`, attached clients)? exit 0 yes / 3 no |
| `atlas down` | stop the running atlas gracefully (runner or TUI) |
| `atlas config check` | validate config, show every error at once |

<p align="center">
  <img src="https://atlas.codeatlas.com.br/media/demo.gif" alt="atlas dev: services boot in order, ]e error jumps, focusable URL and path:line links, find with a hit counter, compact JSON logs, level and time-range filters, and a confirm action that pauses a service" width="100%">
</p>

<p align="center"><sub>↑ real recording, regenerate with <code>vhs demo/demo.tape</code>. Desktop app, agents, crew and more: <a href="https://atlas.codeatlas.com.br">the website and its film</a>.</sub></p>

### stack orchestration (CLI + TUI)

- **knows your dependency graph.** `depends_on: { migrate: completed_successfully, api: healthy }`, plus `started` and `log_ready` (regex on a log line). No more `sleep 10 && bun dev`.
- **restarts.** `restart: on_failure`, exponential backoff 1s → 30s, stops after `max_restarts` and says so.
- **typo-proof config.** `services.web.helth: unknown field (did you mean 'health'?)` before your terminal goes raw. JSON Schema for editor autocomplete.
- **mouse that works everywhere.** tabs, sidebar rows, `⋯` menus, footer hints, modal buttons, palette items, scrollbar drag, all from one render-time click map, so it never drifts.
- **mobile dev built in.** device picker for iOS sims / Android devices, build phase tracking, LAN-vs-loopback dev host injected for Tauri.
- **ssh tunnels that behave.** keepalive, reconnect on Wi-Fi switch, verified reuse across runs, never kills by port.
- **leaves no mess.** exact-PID orphan cleanup, singleton lock, terminal always restored (panic, SIGHUP, Ctrl+Z included).
- **deploy.** atomic, health-gated releases with rollback → [docs/deploy.md](docs/deploy.md).

### logs

- **logs you can actually read.** exact wrap with hanging indent, find with highlight + `n/N`, regex + smartcase, filter vs find, level and time-range filters, JSON (pino/bunyan) compaction, jump between errors, clickable URLs and `path:line`.
- **per-service buffers** so one chatty service can't nuke the rest, and every line also lands in `.logs/` on disk.

### Atlas Desktop

- **one window for many coding agents in parallel.** a project per space, a git worktree per task (with its own port offset, so each worktree runs its own stack), persistent terminals that survive quitting the app.
- **review without leaving.** diff review with notes sent back to the agent, PRs and checks via `gh`, an embedded browser with Design Mode, worktrees on SSH hosts.
- **yours to shape.** Zed-style docks, command palette, rebindable keys and Zed themes.
- **themes.** Atlas Dark and Light (a blue, Tokyo Night based pair) are the defaults, next to Dracula and Alucard by [Zeno Rocha](https://github.com/zenorocha) and [Luxonauta](https://github.com/luxonauta) (MIT), and One; import Ghostty, iTerm, VS Code, Alacritty or Base16 themes, or your own [Dracula Pro](https://draculatheme.com/pro) purchase from a zip.

### GPU terminal

- **a terminal that keeps up.** native Metal renderer (wgpu): 120 Hz, sub-millisecond frames, Kitty graphics + sixel images, color emoji, ligatures, shell integration (jump between prompts, exit codes, cwd), regex search, Kitty keyboard.

### agents & MCP

- **agent-native.** `atlas mcp` is a stdio MCP server: status, logs, log search, restart/stop/start, run actions (with a confirm gate), wait-until-ready. `atlas dev --status` / `--ci` for scripts.
- **live agent status.** omp, Claude Code and Codex show "working / needs you / done" in Desktop, with notifications. `atlas wt` / `atlas term` let agents drive the app back.

## plug your agent in

```bash
atlas setup                        # detects omp / claude / codex and shows what to run
atlas setup claude-code            # dry run: shows exactly what it would change
atlas setup claude-code --apply    # MCP server + skills + hooks for Claude Code
atlas setup codex --apply          # same for Codex (then trust the hooks once in /hooks)
atlas setup omp --apply            # one plugin for OMP: MCP server, hook, rule, subagent, skills
```

Each adds the `atlas` MCP server to the agent's config, makes the Atlas skills available to it, and registers hooks that hand the agent `atlas dev --status` at session start and stop it from launching the interactive TUI. It merges with your existing config (comments and other entries kept), is idempotent, and `--uninstall` removes only what it added. Restart the agent, then ask *"why is api failing?"* or *"restart web and wait until it's ready"*.

Cursor and other MCP clients → manual entry in [docs/mcp.md](docs/mcp.md); details and troubleshooting → [docs/agents.md](docs/agents.md).

## keys you'll actually use

| key | does |
|---|---|
| `0-9` / `Tab` | jump between service tabs |
| `/` then `n` `N` | find in logs (`Tab` = filter mode, `Ctrl+R` = regex) |
| `v` / `V` | level filter (all → warn+ → error) / time range |
| `f` / `G` | follow on/off / jump to newest |
| `J` `W` `T` | JSON compact · wrap · timestamps |
| `]e` `[e` | next / previous error line |
| `:` | command palette (fuzzy, recents first) |
| `m` | service menu (restart / stop / start) |
| `z` | zoom logs (hide sidebar) |
| `M` | release the mouse so you can select text |
| `D` | attached to a runner: detach, services keep running |
| `?` | everything else |

Full list → [docs/tui.md](docs/tui.md).

## docs

Also published at [atlas.codeatlas.com.br/docs](https://atlas.codeatlas.com.br/docs/).

| | |
|---|---|
| [Getting started](docs/getting-started.md) | install, first `atlas.yaml`, first run |
| [One environment per worktree](docs/worktree-environments.md) | ports, start order, database, what an agent can call |
| [Comparison](docs/comparison.md) | agent worktree tools and process runners |
| [Installation](docs/installation.md) | release, update, build from source, uninstall |
| [Concepts](docs/concepts.md) | projects, spaces, worktrees, services, actions, runner, hostd |
| [Configuration](docs/configuration.md) | every field, `atlas.local.yaml`, validation, JSON Schema |
| [TUI](docs/tui.md) | layout, keys, mouse, log viewer, sessions |
| [Desktop](docs/desktop.md) | worktrees, agents, review, browser, SSH hosts, keys |
| [GPU terminal](docs/terminal.md) | renderer, images, shell integration, performance |
| [Logs](docs/logs.md) | collection, storage, search, bursts |
| [CLI](docs/cli.md) | commands, flags, exit codes |
| [Agent setup](docs/agents.md) | `atlas setup omp\|claude-code\|codex`: MCP + skills + hooks |
| [MCP](docs/mcp.md) | tool reference + manual client setup |
| [Runtime](docs/runtime.md) | startup order, restarts, shutdown, cleanup, `.logs/` |
| [Deploy](docs/deploy.md) | atomic, health-gated releases with rollback |
| [Troubleshooting](docs/troubleshooting.md) · [FAQ](docs/faq.md) | when something is off |
| [Architecture](docs/architecture.md) | crates, processes, sockets |

## hacking on Atlas

```bash
scripts/setup.sh           # rustup, bun, frontend deps, cargo-tauri, cargo-deny
cargo build -p atlas-cli   # the real binary (atlas-tui alone is just a lib)
bun run check              # fmt + clippy -D warnings + tests + deny + skills + desktop + mobile — same as CI
atlas link                 # point your installed atlas at the debug build
bun run desktop:dev        # Atlas Desktop with hot reload
```

```
crates/
  atlas-core/    shared types, paths, GitHub release client, crash reports
  atlas-tui/     TUI, runtime, config, MCP server
  atlas-host/    hostd: terminals (PTY/pipe), exec, fs for Atlas Desktop
  atlas-skills/  bundled agent skills + installer
  atlas-term/    GPU terminal: VT, wgpu/Metal renderer, fonts, images
  atlas-desktop/ Atlas Desktop (Tauri 2)
  atlas-cli/     the `atlas` binary
apps/desktop/  Atlas Desktop UI (SvelteKit + @codeatlasdev/ui)
apps/mobile/   Atlas Mobile (Flutter, iOS and Android)
site/          the website (Astro + Svelte); renders docs/ as the docs section
docs/  skills/  scripts/
```

Rust 1.100 (pinned in `rust-toolchain.toml`). CI runs on GitHub Actions for pull requests and `main`; releases are built by GitHub Actions from version tags.

## contributing, security, license

- **Contributing:** read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request. Be kind: [Code of Conduct](CODE_OF_CONDUCT.md).
- **Security:** report vulnerabilities privately via [SECURITY.md](SECURITY.md), not in public issues.
- **Releases:** maintainers, see [docs/release.md](docs/release.md).
- **License:** [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Third-party notices → [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- **Scope:** the Windows files of a release: `atlas.exe`, `atlas-desktop.exe`, the NSIS installer (`Atlas-<version>-x86_64-pc-windows-msvc-setup.exe`) and `Atlas-Setup.exe`. They are built by GitHub Actions from the version tag (`.github/workflows/release.yml`) and signed by SignPath; nothing is signed from a developer's machine. Signing is **pending the Foundation's approval**: until the first signed release, Windows files are unsigned (see [Windows](docs/installation.md#windows)). macOS and Linux files are not part of it.
- **Team roles:** Committers and reviewers are the repository maintainers (see [GOVERNANCE.md](GOVERNANCE.md)). Approvers, who release a signing request, are the members of the GitHub team [`atlas-maintainers`](https://github.com/orgs/codeatlasdev/teams/atlas-maintainers) (currently [@mvilacad](https://github.com/mvilacad) and [@luancoleto](https://github.com/luancoleto)).
- **Privacy:** Atlas does not transfer data to other systems unless you ask it to. It has no telemetry, analytics, crash reporting or accounts. The one request it makes on its own is an update check that reads the public releases of `codeatlasdev/atlas` on GitHub (Atlas Desktop has a *Check for updates automatically* switch in Settings); installing or updating downloads the release from GitHub. Nothing is sent to CodeAtlas or SignPath. Every request is listed in [PRIVACY.md](PRIVACY.md).

<p align="center"><sub>made with too much coffee by CodeAtlas · MIT or Apache-2.0</sub></p>
