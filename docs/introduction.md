---
title: "Introduction"
description: "What Atlas is: an app for working with AI agents that write code. Where to start."
---

# Introduction

Atlas is a free, open-source app for working with AI agents that write code: Claude Code, Codex, omp and OpenCode. Ask in your own words, see what each agent is doing, and decide what goes into your project.

- **Chat and agents in one window.** Every agent of a project is in one list, and the ones that wait for you come first ([Desktop app](desktop.md)).
- **Work that does not collide.** Each task can run in its own git worktree, with its own ports and its own running copy of your app ([One environment per worktree](worktree-environments.md)).
- **You decide.** Agents ask before risky actions, as often as you choose ([Agent setup](agents.md)).
- **Agents that stay.** A crewmate has a name, a memory and its own tasks, on your computer or on a Linux server you own ([Atlas Crew](crew.md)).
- **From the phone.** Answer and follow the work from Atlas Mobile, in preview ([Mobile](mobile.md)).

> **Status.** Atlas is open source (MIT or Apache-2.0) and in alpha. Available now: macOS on Apple silicon, Windows 10/11 x64 and Linux x86_64 (the CLI, the TUI, the MCP server and Atlas Desktop; [download](https://atlas.codeatlas.com.br/download/)); crew servers on Linux x86_64 and aarch64. Coming soon: Intel Macs, Windows on Arm and Linux on Arm desktops.

## Running your project

Atlas also starts your project's services. A modern monorepo needs Postgres, Redis, a migration, an API, a web app and a worker, started in the right order, with the right ports, and restarted when they crash. The usual answers are a pile of `sleep 10 && bun dev`, a `Procfile` with no health checks, or a README nobody reads.

With Atlas you write it once ([step by step](atlas-yaml.md)):

```yaml
name: myapp

infra:
  compose_file: docker-compose.yml

services:
  migrate:
    command: bun run db:migrate
    oneshot: true
  api:
    command: bun run dev:api
    port: auto
    health: http://localhost:${self.port}/health
    depends_on: { migrate: completed_successfully }
    restart: on_failure
  web:
    command: bun run dev:web
    port: auto
    env: { API_URL: "${api.url}" }
    depends_on: { api: healthy }
```

and run `atlas dev`. Postgres and Redis come up, the migration runs first, the API waits until `/health` answers, the web app waits for the API, and crashy services restart with exponential backoff. Every log line goes to the dashboard and to `.logs/` on disk.

## What is in the box

| Piece | What it does | Read |
|---|---|---|
| Runtime | Dependency conditions (`started`, `healthy`, `completed_successfully`, `log_ready`), restart policy, exact-PID orphan cleanup, SSH tunnel, actions with confirm gates | [Runtime](runtime.md) |
| TUI | Tabs per service, log search with regex, level and time filters, JSON log compaction, mouse support, command palette | [TUI](tui.md) |
| Logs | Line assembly that survives bursts, bounded buffers, error/warning jumps, clickable URLs and `path:line` | [Logs](logs.md) |
| Atlas Crew | Crewmates on your own Linux server: permission modes, approvals, automations (schedules, GitHub, webhooks), Telegram, voice | [Atlas Crew](crew.md) |
| Desktop | Spaces per project, a worktree per task, persistent terminals, agent status and notifications, review, PRs, browser | [Desktop app](desktop.md) |
| GPU terminal | Metal renderer at 120 Hz, Kitty graphics and sixel, ligatures, shell integration | [GPU terminal](terminal.md) |
| MCP | Status, logs, restart, actions, wait until ready | [MCP](mcp.md) |
| Agent setup | `atlas setup omp\|claude-code\|codex` wires MCP, skills and hooks | [Agent setup](agents.md) |
| Deploy | Atomic, health-gated releases with automatic rollback | [Deploy](deploy.md) |

## Where to start

1. [Install Atlas](installation.md), open your project and ask for something: [Getting started](getting-started.md).
2. To have Atlas start your project's services, follow the [Quickstart](quickstart.md): `atlas init`, edit, `atlas dev`.
3. Skim [Concepts](concepts.md) to learn the vocabulary (projects, spaces, worktrees, services, actions, hostd).
4. Look things up in [Configuration](configuration.md) and the [CLI reference](cli.md).

Something broken? See [Troubleshooting](troubleshooting.md) and the [FAQ](faq.md). Want to hack on Atlas itself? See [Architecture](architecture.md) and [Contributing](contributing.md).
