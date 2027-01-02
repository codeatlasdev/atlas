---
title: "Getting started"
description: "Install Atlas, ask an agent for something, and let Atlas run your project."
---

# Getting started

Install the app, open your project and ask for something. Running your project's services with Atlas comes after, and only if you want it.

## 1. Install

Get the app from the [download page](https://atlas.codeatlas.com.br/download/), for macOS, Windows and Linux. You also need one of the agents on your computer, signed in to your account: Claude Code, Codex, omp or OpenCode.

Prefer the terminal?

```bash
curl -fsSL https://atlas.codeatlas.com.br/install.sh | sh
atlas version
```

The installer verifies the release checksum, puts `atlas` in `~/.atlas/bin` and wires your `PATH` (open a new shell afterwards). Prebuilt releases cover macOS on Apple silicon, Linux x86_64 and Windows x64; Linux users can also install a [.deb, .rpm, Arch package or AppImage](installation.md#linux-packages), and on Windows you run `irm https://atlas.codeatlas.com.br/install.ps1 | iex` in PowerShell instead ([Windows](installation.md#windows)). Manual install, updates and uninstalling: [Installation](installation.md).

## 2. Ask for something

Open Atlas. The first time, it looks for your projects (or you add a folder) and asks which agent new chats use. Then write what you want in the message box, in your own words. The agent works, asks before risky actions, and shows what changed. See the [Desktop app](desktop.md).

## 3. Optional: describe your stack

Atlas can also start your project's services, in order, and keep an eye on them.

In your project root:

```bash
atlas init                              # scaffold atlas.yaml
atlas config schema > .atlas.schema.json   # editor autocompletion
```

```yaml
# yaml-language-server: $schema=.atlas.schema.json
name: myapp

services:
  database:
    port: 5432            # no command: externally managed (docker), port-watched

  api:
    command: bun run dev:api
    port: 3000
    health: http://localhost:3000/health
    depends_on: [database]
    open_key: a

  web:
    command: bun run dev:web
    port: 3001
    depends_on: [api]

infra:
  compose_file: docker-compose.yml
```

`atlas config check` validates it and prints every error at once. Every field is documented in [Configuration](configuration.md).

## 4. Run it

```bash
atlas dev
```

A tab per service, merged logs on **All**, service states in the sidebar. `?` shows the keys, `/` searches the logs, `q` quits and stops everything. See the [TUI guide](tui.md).

To leave the stack running in the background: `atlas dev --detach`, then `atlas dev` to attach and `atlas dev stop` to stop.

## Then one per agent

Add a git worktree and start an agent in it: with `port: auto` instead of the fixed numbers above, it runs its own copy of the stack. See [One environment per worktree](worktree-environments.md).

## What next

| I want to… | Read |
|---|---|
| walk through the whole flow with more detail | [Quickstart](quickstart.md) |
| understand the vocabulary | [Concepts](concepts.md) |
| use the native app | [Desktop app](desktop.md) |
| let an AI agent read logs and restart services | [Agent setup](agents.md), [MCP](mcp.md) |
| find a flag or exit code | [CLI reference](cli.md) |
| fix something that broke | [Troubleshooting](troubleshooting.md) |
