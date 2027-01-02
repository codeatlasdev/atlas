---
title: "atlas.yaml in ten minutes"
description: "How to write an atlas.yaml: start from `atlas init`, then start order, health checks, environment variables, a database, actions, and what an agent may do. Working examples to copy."
---

# atlas.yaml in ten minutes

`atlas.yaml` says how your project runs. One command starts everything in order, for you and for any agent. You do not need it to talk to agents in Atlas: it is for projects that have something to run.

## 1. Let Atlas write the first version

```bash
atlas init --dry-run    # shows the file and writes nothing
atlas init              # writes it
atlas config check      # says OK, or every error at once
```

It looks at your `package.json`, workspaces, `go.work` and compose file. Without an `atlas.yaml`, `atlas dev` already runs what it detects.

## 2. A complete small project

An API and a site, where the site waits for the API:

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
name: shop
primary: web

services:
  api:
    command: bun run dev:api
    port: auto
    health: http://localhost:${self.port}/health
    restart: on_failure

  web:
    command: bun run dev:web
    port: auto
    depends_on: { api: healthy }
    env:
      VITE_API_URL: ${api.url}
```

- `port: auto`: Atlas picks a free port for each copy of the project and passes it as `PORT`.
- `${api.url}`: the address of `api` in this copy. Never write its port by hand.
- `primary`: the service that answers at `shop.localhost`. See [Local URLs](local-urls.md).
- The first line gives you completion in the editor.

Run it with `atlas dev`. In the background: `atlas dev --detach`.

## 3. Start order

`depends_on` waits for a condition:

| Condition | Waits until |
|---|---|
| `healthy` | the other service answers |
| `completed_successfully` | it ran and ended well: a migration |
| `log_ready` | a line of its log matches its `ready_log` |
| `started` | it was started |

```yaml
services:
  migrate:
    command: bun run db:migrate
    oneshot: true
  api:
    command: bun run dev:api
    port: auto
    depends_on: { migrate: completed_successfully }
```

## 4. A database

**One for everybody**, from your compose file. Its port is fixed, because the compose file says so:

```yaml
infra:
  compose_file: docker-compose.yml
services:
  db: { port: 54321 }     # no command: Atlas only waits for it
  api:
    command: bun run dev:api
    port: auto
    depends_on: { db: healthy }
```

**One per copy of the project**, so agents do not touch each other's data: run it as a service with `port: auto`. The recipe is in [A database per worktree](worktree-environments.md#a-database-per-worktree). Atlas never copies a database by itself.

## 5. Variables and secrets

```yaml
env_files: [.env]           # given to every service; keep it out of git
services:
  api:
    command: bun run dev:api
    port: auto
    env: { LOG_LEVEL: debug }   # wins over .env
```

What changes only on your computer goes in `atlas.local.yaml`, also out of git:

```yaml
services:
  api:
    env: { DEBUG: "1" }
```

## 6. Commands you repeat

```yaml
actions:
  - key: c
    label: Run the checks
    command: bun run check
  - key: R
    label: Reset the local database
    command: bun run db:reset
    confirm: "This erases the local data. Continue?"
```

You press the key in the dashboard. An agent can run them too, and one with `confirm` only after you say yes.

## 7. What an agent may do

Without this block an agent can start, stop and restart services and run actions. To only let it look:

```yaml
agents:
  control: deny
```

Or service by service: [agents](configuration.md#agents).

## Common mistakes

| Written | Better |
|---|---|
| `port: 3000` | `port: auto`: a fixed port breaks the second copy of the project |
| `API_URL: http://localhost:3001` | `API_URL: ${api.url}` |
| `health: http://localhost:3000/health` | `health: http://localhost:${self.port}/health` |
| `sleep 10 && bun dev` | `depends_on: { api: healthy }` |
| `command: docker compose up` | `infra: { compose_file: … }`, or `up -d` |
| `env_files` or `agents` in `atlas.local.yaml` | only in `atlas.yaml` |

After any edit: `atlas config check`, then `atlas_reload` (an agent), or start `atlas dev` again. Where a value comes from: `atlas config explain`.

Every field, with its type and default: [Configuration](configuration.md).
