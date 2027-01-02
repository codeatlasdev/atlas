---
title: "FAQ"
description: "Price, privacy, platforms, supported agents, and how Atlas differs from Conductor, Paseo and docker compose."
---

# FAQ

## What is Atlas, in one sentence?

An app for working with several AI coding agents on one screen: ask in your own words, see who needs you, and approve what matters. Each task can have its own copy of the project with its own running app ([how](worktree-environments.md)).

## How is it different from Conductor, Paseo or an agent's own worktree mode?

They give each agent a worktree; some also give it a port or run its dev server. The [comparison](comparison.md) says which does what, with links.

## How is it different from `docker compose`, `foreman` or `process-compose`?

`docker compose` runs containers; Atlas runs your *processes* (and calls `docker compose up -d` for the infrastructure), once per worktree. Compared with other process runners it does not do file-watch restarts or replica scaling ([table](comparison.md#process-runners)).

## Does it run on Linux or Windows?

Atlas is for everyone, and we are shipping it platform by platform. Available now: macOS on Apple silicon, Linux x86_64 and Windows 10/11 on x64 (the CLI, the TUI, the MCP server and Atlas Desktop). On Linux you can use the installer script, or a [.deb, .rpm, Arch package or AppImage](installation.md#linux-packages); on Windows, `irm https://atlas.codeatlas.com.br/install.ps1 | iex` in PowerShell or the setup `.exe` from the release page ([what differs on Windows](installation.md#windows)). Coming soon: Intel Macs and Linux on ARM; you can ask to be notified on the [download page](https://atlas.codeatlas.com.br/download/). On Linux and Windows, Atlas Desktop renders terminals with xterm.js (the native GPU terminal uses Metal, so it is macOS only), and the runtime is still mostly exercised on macOS: please [report what breaks](https://github.com/codeatlasdev/atlas/issues/new).

## Does Atlas send my data anywhere?

No telemetry. The CLI talks to GitHub to check for and download releases, and `gh` (if you use pull-request features in the desktop app) talks to GitHub as you. Agent hooks post to a loopback server inside the desktop app, token-protected and 127.0.0.1 only. Atlas never ships or reads your env files except to inject them into your own services.

## Where are my logs?

`<project>/.logs/<service>.log`, ANSI stripped. See [Logs](logs.md).

## Why does quitting not run `docker compose down`?

Stopping and starting containers on every session is slow, and on some Macs restarting the container runtime has crashed it. Infra containers are left running (`restart: unless-stopped` containers survive between sessions). Run `docker compose down` when you want them gone.

## Why did Atlas not kill the process on my port?

Atlas only ever signals PIDs it spawned (recorded in `.logs/.pids`) and their descendants. Killing "whatever listens on a port" can hit a container runtime's port forwarder or an unrelated tool, so it is deliberately not done.

## Can services outlive my terminal?

Yes: `atlas dev --detach` starts a background runner. `atlas dev` attaches a TUI, `D` detaches, `atlas dev stop` stops everything.

## Can two worktrees run the same stack?

Yes. With `port: auto` each checkout gets ports of its own, however the worktree was made. Fixed ports are shifted only in worktrees made by Atlas Desktop or the phone app. A database is not copied by itself: see [One environment per worktree](worktree-environments.md#a-database-per-worktree).

## Which agents are supported?

omp, Claude Code, Codex and OpenCode, with one command each (`atlas setup omp`, `claude-code`, `codex` or `opencode`, plus `--apply`). Any MCP client, such as Cursor, can use `atlas mcp` with a manual entry. See [Agent setup](agents.md) and [MCP](mcp.md).

## Why does `atlas dev` refuse to run when an agent starts it?

The hooks that `atlas setup` installs stop agents from launching the interactive TUI, which would hang their shell. They are pointed at `atlas dev --status` and the MCP tools instead. `atlas dev --detach` or `--headless` is fine for an agent.

## Is `atlas.yaml` compatible between versions?

Within a major version, yes. New fields are additive; unknown fields are errors, so regenerate the JSON Schema after updating (`atlas config schema > .atlas.schema.json`). See the [changelog](https://github.com/codeatlasdev/atlas/blob/main/CHANGELOG.md).

## Can I use my own terminal theme and shortcuts in the desktop app?

Yes. Settings → Appearance shows every theme as a card (Atlas Dark and Atlas Light by default, with Dracula, Alucard and One), can import your Ghostty, iTerm, VS Code, Alacritty or Base16 theme (or a zip or folder of themes you own), and gives the terminal its own theme. Themes use the Zed theme format (drop files in `~/.atlas/themes/`, reloaded as you save), and every shortcut is a named command you can rebind in Settings → Keyboard shortcuts or under `keymap` in `~/.atlas/desktop/settings.json`.

## How do I contribute?

Read [Contributing](contributing.md). Bugs and ideas go to the [issue tracker](https://github.com/codeatlasdev/atlas/issues).
