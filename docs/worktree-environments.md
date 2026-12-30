---
title: "One environment per worktree"
description: "Give every coding agent its own running app: ports, start order, health, database, and what the agent can call."
---

# One environment per worktree

Two agents in two git worktrees do not edit each other's files. They still share one running app unless each worktree starts its own. Atlas starts your project's services once per worktree.

## What each worktree gets

| | How |
|---|---|
| Its own code | git worktree: `git worktree add`, Atlas Desktop, the phone app, or an agent's own worktree mode |
| Its own ports | `port: auto`, or a port offset for worktrees Atlas makes |
| Start order | `depends_on`: `started`, `healthy`, `completed_successfully`, `log_ready` |
| Health | the port, or an HTTP `health:` URL |
| Logs | `.logs/<service>.log` inside the worktree |
| Control for the agent | the [MCP server](mcp.md), which acts on the worktree the agent was started in |

Commit `atlas.yaml`. A new worktree holds only committed files.

## Ports

`port: auto` leases each checkout a port of its own and keeps it until the worktree is deleted. It works however the worktree was made. `atlas init` writes it for workspace packages whose script names no port. See [Automatic ports](configuration.md#automatic-ports).

A fixed `port: 3000` is the same number in every worktree, so the second stack fails with `port 3000 held by PID …`. Worktrees made by Atlas Desktop or the phone app are the exception: each gets an offset (100, 200, …) that is added to its fixed ports, also when an agent starts the stack from a terminal.

In both cases, do not write a port number inside a command or an address. Use `${self.port}` and `${api.url}`:

```yaml
name: myapp

services:
  api:
    command: bun run dev
    port: auto
    health: http://localhost:${self.port}/health
    restart: on_failure
  web:
    command: bun run dev
    port: auto
    env: { API_URL: "${api.url}" }
    depends_on: { api: healthy }
```

`restart` is `no` unless you set it: without `on_failure` a service that crashes stays down.

## A database per worktree

Atlas does not copy a database. What happens with a compose file under `infra:`:

- **Compose file at the repository root.** Each worktree is a compose project of its own (compose names it after the folder), but the published port is the same. The second stack marks the database `failed` and says which container has no port. In a worktree made by Atlas the offset also moves the port Atlas waits for, which the compose file does not follow, so the database is marked `failed` there too.
- **Compose file in a subfolder** (`infra/compose.yml`). Compose names every checkout's project `infra`, so all worktrees share one container and one database. A migration run in one worktree changes what the others see.

For a database of its own in each worktree, run it as a service:

```yaml
services:
  db:
    command: docker rm -f myapp-db-$(basename "$PWD") >/dev/null 2>&1; docker run --init --rm --name myapp-db-$(basename "$PWD") -p ${self.port}:5432 -e POSTGRES_PASSWORD=dev postgres:alpine
    port: auto
    ready_log: listening on IPv4 address
  api:
    command: bun run dev
    env: { DATABASE_URL: "postgres://postgres:dev@localhost:${db.port}/postgres" }
    depends_on: { db: healthy }
```

This database is empty at every start: add a migration service between `db` and `api`, or a named volume per worktree to keep the data. The `command` uses `sh`, so this form is for macOS and Linux.

## Files git does not carry

`.env` files and other ignored files are not in a new worktree. Worktrees made by Atlas Desktop or the phone app can link or copy them with [`worktree.shared`](configuration.md#worktree). With plain git, copy them or use your agent's option for it.

## What the agent calls

Connect the agent once with `atlas setup claude-code --apply` (or `codex`, `omp`; see [Agent setup](agents.md)).

| Tool | Does |
|---|---|
| `atlas_up` | starts this worktree's stack in the background and returns state, port and URL of each service |
| `atlas_status` | the same, any time |
| `atlas_logs`, `atlas_logs_search` | reads this worktree's logs |
| `atlas_restart_service` | restarts one service |
| `atlas_wait_ready` | waits until the services are running and healthy |

No tool stops the whole stack: you do, with `atlas dev stop` in the worktree. [`agents:`](configuration.md#agents) in `atlas.yaml` limits what an agent may control.

## What it does not do

It is not a sandbox. Every stack runs on your machine, with your user, your network and your containers. Two stacks use twice the memory.
