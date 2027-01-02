---
title: "Configuration"
description: "Reference of atlas.yaml: every field with its type and default, atlas.local.yaml, validation and the JSON Schema."
---

# Configuration: `atlas.yaml`

Every field. To write your first file, start with [atlas.yaml in ten minutes](atlas-yaml.md); for names instead of port numbers, [Local URLs](local-urls.md).

`atlas.yaml` is optional. Atlas looks for it in the directory you run it from (`atlas dev --dir <path>` to point elsewhere); `atlas.local.yaml` next to it is merged on top for per-machine overrides. Without one, see [No atlas.yaml](#no-atlasyaml-detected-config).

Contents: [Top level](#top-level-fields) · [services](#services) · [depends_on](#depends_on) · [restart policy](#restart-policy) · [profiles](#profiles) · [infra](#infra) · [tunnel](#tunnel) · [actions](#actions) · [mobile](#mobile) · [env_files](#env_files) · [local overrides](#local-overrides-atlaslocalyaml) · [validation](#validation) · [JSON Schema](#json-schema-editor-autocomplete) · [full example](#full-example)

Unknown keys are errors at every depth (with a "did you mean" hint), so a typo never silently does nothing.

## No atlas.yaml: detected config

`atlas dev` (TUI, `--detach`, `--headless`, `--ci`), `atlas dev stop`, `atlas mcp` and Atlas Desktop work in a folder that has no `atlas.yaml`. Atlas builds the config in memory from what it finds, the same one `atlas init` would write:

| Found | Services |
|---|---|
| `package.json` | every script named `dev`, `dev:*`, `start`, `start:*` or containing `serve` (command = the script's body, port from `--port N` / `PORT=N` when present, else [`port: auto`](#automatic-ports)) |
| a workspace (`package.json` `workspaces`, `pnpm-workspace.yaml`; turbo, nx and the like run on top of these) | one service per package with a `dev` (else `start`) script, named after the package without its scope (`@shop/web` → `web`), run from its folder (`dir: apps/web`, `<package manager> run dev`) with `port: auto` unless the script names a port; the package's own `dev` at the root (`turbo dev`) is not a service. The frontend app (Next, Astro, Vite + React/Vue/Svelte…; `web`, `app`, `site` first) is the [`primary`](#hostnames). A package's `.env.example` key that points at another service, by its port (`http://localhost:4000`) or its name (`API_URL`, `VITE_API_URL`, `NEXT_PUBLIC_API_URL`), becomes `${api.url}` in its `env:` |
| `go.work` | one `go run .` service per used module that holds a `package main`, run from its folder |
| a compose file at the root | offered as `infra.compose_file`, commented out: starting containers is your call |
| a workspace package whose `dev` script is `docker compose [-f <file>] up` | not a service: its file is `infra.compose_file`, and each compose service that publishes a port is a service without a command |
| env examples in a workspace | fixed ports: a package's `PORT`; the root's `<SERVICE>_URL` on localhost, `APP_URL` for the primary, and `PORT` when exactly one app is not a frontend |
| `pyproject.toml` / `requirements.txt`, `Cargo.toml`, `go.mod` | the language's usual run command, when one is detected |
| nothing | no services: the stack starts empty, and `atlas -- <cmd>` adds [ad-hoc services](cli.md#atlas----cmd) to it |

Every run on a detected config prints one line, e.g. `no atlas.yaml: using detected config (services: dev); save it with 'atlas init'`. **Nothing is written implicitly**; `atlas init` (or "Save as atlas.yaml" in Atlas Desktop) writes exactly what was detected, after which the file is the source of truth. `atlas.local.yaml` still layers on top of a detected config, and an `atlas.yaml` that exists is never replaced by detection (a broken one is an error, not a fallback). `atlas config check` and `atlas deploy` still need a real file.

## Top-level fields

| Field | Type | Default | Description |
|---|---|---|---|
| `name` | string | **required** | Project name (shown in the TUI, used in copied logs, returned by MCP). |
| `services` | map | **required** | Service name → [service definition](#services). Order in the file does not matter; Atlas sorts by `depends_on`. |
| `proxy` | bool | `true` | `false` keeps the project off the [local proxy](local-urls.md): URLs stay `http://localhost:<port>`. `ATLAS_PROXY=0` does it for one run. |
| `primary` | service name | the only service with a `port` | The service that gets the project's bare hostname. See [Hostnames](#hostnames). |
| `routes` | map | `{}` | HTTP backends Atlas does not run but should name: `mailpit: 8025`. See [routes](#routes). |
| `pre_command` | string | auto-detect | Shell command run in the background before the dashboard needs dependencies. See [pre_command](#pre_command). |
| `pre_command_when` | `always` \| `lockfile` | `always` with a `pre_command`; `lockfile` when auto-detecting | When `pre_command` runs. See [pre_command](#pre_command). |
| `profiles` | map | `{}` | Named service groups for `atlas dev --profile NAME`. See [profiles](#profiles). |
| `infra` | object | none | [Docker compose](#infra) file started before app services. |
| `tunnel` | object | none | [SSH tunnel](#tunnel) opened at boot and supervised. |
| `actions` | list | `[]` | [Custom key-bound commands](#actions). |
| `env_files` | string list | `[]` | [Dotenv files](#env_files) injected into every service and action. |
| `mobile` | object | `{}` | [iOS/Android settings](#mobile) for `platform:` actions (normally in `atlas.local.yaml`). |
| `deploy` | object | none | Release engine for `atlas deploy`. See [deploy.md](deploy.md). |
| `affected` | object | none | What a change affects, for the MCP tool [`atlas_affected`](mcp.md#atlas_affected): a plugin `command` or declared `rules`. See [affected](#affected). |
| `worktree` | object | none | What a new worktree receives: files to link or copy, and its setup. See [worktree](#worktree). |
| `land` | object | `how: ready` | How `atlas work land` ends a proven change. See [land](#land). |
| `agents` | object | everything allowed | What AI agents may do through [MCP control tools](#agents). `agents: { control: deny }` makes them read-only. |

### pre_command

Atlas runs it in the project root (through `sh -c`). Whether it runs on a given start depends on [`pre_command_when`](#pre_command_when) (below). Same logic in every mode:

- **TUI** (`atlas dev`): in the background while the dashboard opens; app services wait for it to finish before they start (infra still comes up meanwhile). A "Dependencies installed" toast on success; on failure an error toast `pre_command failed: exit N: <last stderr line>` and the services start anyway (they fail with their own errors if dependencies are really missing).
- **`--headless`**: runs **before** any service starts; success prints `dependencies installed`, failure is logged (`pre_command failed: …`) and startup continues.
- **`--ci`**: runs **before** any service starts; a failure aborts the run with exit code `1` and JSON `{"ok": false, "reason": "pre_command failed: exit N: …", "services": []}`.

- **Omitted**: auto-detect, JS projects only (a `package.json` must exist; Rust/Go projects never run it). If `node_modules` is missing, or a lockfile (`bun.lock`, `pnpm-lock.yaml`, `yarn.lock`, `package-lock.json`) is newer than `node_modules/.atlas-installed` (or `node_modules` itself), Atlas runs `bun install`, `pnpm install --frozen-lockfile`, `yarn install --frozen-lockfile` or `npm ci`, picked by which lockfile exists (bun, pnpm, yarn, else npm).
- **Non-empty string**: run that command instead of the auto-detected one. By default (`pre_command_when: always`) it runs on **every** start, so `pre_command: bun install` does what you expect even when `node_modules` is fresh. With `pre_command_when: lockfile` it runs only under the staleness check above (your command must then create `node_modules`, or it re-runs on every start).
- **`""`** (empty string): never install. Typical in `atlas.local.yaml` when you manage dependencies yourself. Not even "Run now" runs it.

#### pre_command_when

- `always` (default when `pre_command` is a non-empty string): run on every start.
- `lockfile`: run only when `node_modules` is missing or a lockfile is newer than `node_modules/.atlas-installed`.
- The auto-detected installer (no `pre_command`) **always** uses `lockfile`, whatever this field says: `npm ci` deletes `node_modules`, so it is never run unconditionally.
- May be overridden in `atlas.local.yaml` (replaces the base value).

#### Output and "Run now"

Every run that actually executes writes its combined stdout+stderr to `.logs/setup.log` (first line `$ <command>`, last line `exit status: N`; truncated per run) and its state to `.logs/setup.json` (`{"state": "running" | "ok" | "failed", "command", "started_at", "finished_at", "reason"}`). A run skipped by the gate leaves both files untouched. Atlas Desktop shows the command, schedule, last status and the output in a **Setup** section of the project overview, with a **Run now** button that runs the command once regardless of `pre_command_when`.

## services

```yaml
services:
  database:                 # no command: externally managed
    port: 5432

  api:
    command: air
    dir: apps/api           # optional working directory (relative to project root)
    port: auto
    health: http://localhost:${self.port}/health
    depends_on: [database]
    env: { LOG_LEVEL: debug }
    open_key: a
    critical: true
    critical_help: "Run `bun run db:up` and retry"
```

| Field | Type | Default | Description |
|---|---|---|---|
| `command` | string | none | Shell command, run as `sh -c "<command>"` in the project root (or `dir`), so `cd`, `&&`, pipes and redirects work. **Omitted = externally managed** (docker, a system service): Atlas never spawns it and only watches its `port`. |
| `dir` | string | project root | Working directory, relative to the project root. |
| `port` | integer (u16) or `auto` | none | TCP port. `auto`: Atlas gives this checkout a port of its own, see [Automatic ports](#automatic-ports). Used for readiness/health probing (a service that listens on `127.0.0.1` **or** on `::1` counts as up: a dev server bound to `localhost` takes whichever family the host resolves first), shown in the sidebar, injected into the child as `PORT`, and default target of `open_key`. |
| `health` | string | none | HTTP(S) URL used as the health probe instead of the plain port check. Atlas sends a real `GET` (2 s timeout, redirects not followed): **2xx and 3xx are healthy**, 4xx/5xx, timeouts and connection errors are not. `https://` works. |
| `ready_log` | regex | none | A stdout/stderr line (ANSI stripped) matching this Rust regex marks the service ready. It replaces the port/health liveness probe for that service and satisfies `log_ready` dependents; a `ready:` probe still runs, its bare `http:` path resolved against the service `port`. Must be a valid regex. |
| `depends_on` | list or map | none | Start gate, see [depends_on](#depends_on). |
| `restart` | `no` \| `on_failure` \| `always` | `no` | See [restart policy](#restart-policy). |
| `max_restarts` | integer | `5` | Consecutive restarts before giving up (`Failed`). `0` = unlimited. |
| `oneshot` | bool | `false` | The command is a task that exits (migration, seed). Exit `0` is success (`stopped`, shown as `done`), not a failure. Implied when any dependent uses `completed_successfully`. |
| `start_timeout` | seconds | `60` | How long the service may stay `starting` (port, `health` or `ready_log` not satisfied). When it runs out the service is marked `failed` with a hint that names what it waited for (`start timeout: nothing accepted connections on :3001 (127.0.0.1 or ::1) within 60s. Check the service listens on that port, or raise start_timeout`), and `critical: true` fires the critical alert. The process is **not** killed: if the port opens or the `ready_log` line arrives late, the service goes `running` and the failure is cleared. Until then the sidebar shows `waiting for :3001 (12s)` / `waiting for ready_log (12s)`. `0` disables the timeout. |
| `autostart` | bool or `on_request` | `true` | `on_request` = not started at boot either (needs a `port`); the first request to its name through the [local proxy](cli.md#atlas-dev-proxy) starts it, and that request (and the others of the same page load) waits for it. A service someone stopped stays stopped; one that crashed is not restarted by a request. `false` = not started at boot; the service sits `stopped` until you start it from the service menu (`m`), the command palette or MCP (`atlas_start_service`), or name it on the command line (`atlas dev lab`, or through `--profile`; a lazy service pulled in only as a dependency still waits). Start does not wait for `depends_on`. `atlas config check` warns when an autostarting service depends on one that is not (it waits until that one is started, or requested for `on_request`). |
| `idle_stop` | seconds | none | With `autostart: on_request` (else a config error): stop the service again after this long without a request through the proxy, so a rarely used service gives back its memory; the next request starts it. The last request is the time of its [request log](cli.md#atlas-dev-proxy) line, and a request in flight counts for as long as it lasts: a slow answer, a stream or an open WebSocket (HMR) keeps the service up; it is never stopped while another running service depends on it (calls between services skip the proxy), and a line in its log says why it stopped. |
| `critical` | bool | `false` | When the service is `Failed`, the sidebar shows a blocking **ISSUES** entry with the service's last log line. |
| `critical_help` | string | none | Hint shown under that alert (only meaningful with `critical: true`). |
| `enabled` | bool | `true` | `false` skips the service entirely. Mostly used from `atlas.local.yaml`. |
| `env` | map string→string | `{}` | Extra environment variables for this service only. |
| `open_key` | single character | none | Dashboard key that opens the service in the browser. |
| `port_env` | string | none | Another variable that also gets the port, for servers that do not read `PORT` (`port_env: SERVER_PORT` for Laravel). `PORT` is still set. |
| `open_url` | string | the service's address: its [name](local-urls.md) while the proxy serves the project, else `http://localhost:<port>` | URL opened by `open_key` instead of the default. |
| `host` | string | the service name | Replaces the service name in its [hostname](#hostnames): `host: www` gives `www.shop.localhost`. |
| `hide_logs` | bool | unset | `true`: no dedicated tab for this service, and its lines are left out of the **All** tab. Unset: a service with a `command` has a tab; one without (a container) gets a tab only once it has failed, to show why. `false` always gives it a tab. Logs are still written to `.logs/<name>.log`. |
| `lock_file` | string | none | Path (relative to project root) to a JSON file holding `{"pid": N}`, e.g. `apps/ai/.mastra/dev.lock`. Atlas cleans stale locks before the service starts, see [lock files](runtime.md#lock-files-lock_file). |
| `max_memory` | size (`512M`, `4G`) | none | Hard memory ceiling for the service's whole process tree. Atlas samples memory and CPU every 5 s (on macOS the physical footprint, compressed pages included, as in Activity Monitor); over the ceiling for two samples in a row, `on_memory_max` decides: `restart` (default) restarts it with an alert and, after 3 restarts in a run, stops it and marks it failed; `notify` only alerts. A guard for leaking dev servers. See [Memory](#memory). Usage is shown per service in Atlas Desktop and in `atlas_status` (`mem_mb`, `cpu`). |
| `memory_warn` | size (`512M`, `1.5GB`) | none | Soft budget, below `max_memory`: over it for two samples in a row the service turns `degraded` with the reason (`using 2.1 GB, over memory_warn 1.5 GB`) and nothing is killed. See [Memory](#memory). |
| `on_memory_max` | `restart` \| `notify` | `restart` | What Atlas does when the service stays over `max_memory`: `restart` (bounded to 3 per run, then `failed`) or `notify` (one alert, left running and `degraded`). |
| `health_timeout` | seconds | `2` | How long one liveness probe (the `health` GET, or the TCP connect to `port`) may take before it counts as a miss. See [Health and readiness](#health-and-readiness). |
| `failure_threshold` | integer | `3` | Liveness misses in a row, while the process is alive and after it answered once, before the service turns `unhealthy`. `0` is treated as `1`. |
| `ready` | object | none | Readiness probe, separate from liveness: `http` (path or URL) with an optional `status`, or a `command`, plus `timeout`. While liveness passes but this fails, the service is `degraded`. See [Health and readiness](#health-and-readiness). |
| `on_unhealthy` | `notify` \| `restart` | `notify` | What Atlas does when the service turns `unhealthy`: `notify` shows the state, raises an alert and keeps the log context; `restart` also restarts it (same budget and delays as `max_restarts`). |
| `remote` | object | none | The service runs on another machine; Atlas forwards its local `port` there over SSH instead of running it. `ssh` (a `~/.ssh/config` host or `user@host`), `port` (where the service listens on that side), `host` (default `localhost`, as seen from the SSH host). Needs `port`, excludes `command`. See [Remote services](#remote-services). |

Notes:

- **Command-less services** ("infra" services) with a `port` are probed after `docker compose up -d`: Atlas waits up to 30 s for the port to accept connections, then marks the service `running` or `failed`. A command-less service without a port is never probed.
- **Environment** of a spawned service, lowest to highest precedence: inherited environment < the addresses of the project's services (`ATLAS_URL_*`, `ATLAS_INTERNAL_URL_*`) < [`env_files`](#env_files) < the service's `env:` < variables Atlas injects (`PORT` when `port` is set, `FORCE_COLOR=1`, `BROWSER=none`; `NO_COLOR` is removed). Stdin is `/dev/null`.
- **Readiness** without `ready_log`: a successful `GET` of the `health` URL, else a TCP connect to `port`, else the process being alive. A service with a web address (`open_url` on `http(s)`, or `open_key`) and no `health` must also **answer** on its port before it is `running`: Atlas sends `GET /` and any status counts, as does the server closing the connection (an HTTPS-only server, a database, gRPC). A port that accepts and stays silent, such as a dev server still compiling its first page, keeps the service `starting` with that reason; `start_timeout` does not fail it. A command with no port, no health and no `ready_log` is `running` once it has stayed alive for **2 seconds** (a process that crashes inside that window, e.g. in a restart loop, never turns green and never satisfies a `healthy` dependent). `atlas config check` prints a non-fatal `warning:` (exit code stays `0`) when a `healthy` dependency targets such a service.
- Every service command gets the `DOCKER_HOST` Atlas detected (OrbStack, rootless or the system socket), unless `DOCKER_HOST` or `DOCKER_CONTEXT` is already set. On Windows Atlas sets none.
- **Stop** asks a service to exit first (`SIGTERM`; Ctrl+Break on Windows, which Node reports as `SIGBREAK`) and ends what is left after a short grace, including programs whose parent already exited on Windows.
- `open_key` and action `key` values must not collide with [built-in keys](tui.md#key-bindings) or each other; `atlas config check` rejects clashes.

### Health and readiness

Two separate questions, two separate settings:

- **Liveness** (is it answering?) is the `health` URL or `port` probe. Each probe waits `health_timeout` seconds (default `2`). Once the service has answered at least once, `failure_threshold` misses in a row (default `3`) while the process is still alive turn it `unhealthy`. A single answer resets the count, and the misses before the first answer never count (startup is [`start_timeout`](#services)'s business). A service with a `ready_log` is not port-probed.
- **Readiness** (is it usable?) is the optional `ready:` probe, run only **while liveness passes** (a hung service's endpoints would time out too, and `unhealthy` already says so). It runs on every health tick (1 s) until it first passes, and again on every tick after a restart, a liveness miss or a failure; once it has passed it runs every **20 seconds**, so a dev server does not render a page every second for the life of the service (liveness covers the rest). A service without `ready:` behaves as before.

```yaml
services:
  api:
    command: bun run dev:api
    port: 24310
    health: http://localhost:24310/health     # liveness
    health_timeout: 2                         # seconds per probe (default 2)
    failure_threshold: 3                      # misses in a row before `unhealthy` (default 3)
    on_unhealthy: restart                     # notify (default) | restart
    ready:                                    # readiness
      http: /ready                            # path on the service `port`, or a full http(s):// URL
      status: 200                             # optional; default: any 2xx
      timeout: 5                              # seconds per probe (default 5)
  worker:
    command: bun run dev:worker
    ready:
      command: ./scripts/queue-ready.sh       # sh -c in the service `dir`; exit 0 = ready
```

| `ready` field | Type | Default | Description |
|---|---|---|---|
| `http` | string | none | A path (`/ready`), resolved against the service `port` on whichever loopback address the service listens on (`127.0.0.1`, else `::1`), or a full `http://` / `https://` URL. A bare path without a `port` on the service reports `ready http '/ready' needs the service port`. |
| `status` | integer | any `2xx` | Exact status code expected from `http`. Any other code is a failure (`GET /ready → 503 (expected 200)`). |
| `command` | string | none | Shell command run as `sh -c` in the service's `dir` (project root when unset), stdin `/dev/null`; exit `0` = ready. A failure reports the exit code and the last non-empty stderr line. |
| `timeout` | seconds | `5` | How long one readiness probe may take (`` `cmd` timed out after 5s `` for a command). |

Set **exactly one** of `http` or `command`; `atlas config check` rejects both or neither. Unknown keys under `ready` are errors like everywhere else.

What the verdict is for a service with a live process:

| Liveness | `ready` / log | State |
|---|---|---|
| answers | passes (or none configured), no repeating error | `running` |
| answers | `ready` probe fails | `degraded`, reason `ready probe failed: <error>` |
| answers | the same error line 3 times within 60 s (numbers, timestamps, UUIDs and hex ids normalised, so `timeout after 31ms` and `timeout after 87ms` count as one) | `degraded`, reason `repeating error: <line>` |
| misses, fewer than `failure_threshold` | | unchanged (a dev server's hot restart closes its port for a moment) |
| misses `failure_threshold` in a row after it answered once | | `unhealthy` |

`unhealthy` beats `degraded`, and a failing `ready` probe beats a repeating log line (it carries the endpoint's own error). `degraded` clears by itself when the probe passes again or the error stops repeating; `unhealthy` clears when the service answers again. `unhealthy` is for a process that is **alive**: a process that exits is `failed`, as before, and a service that was never healthy is still `starting`. Concepts: [Service states](concepts.md#service). Runtime details: [Health states](runtime.md#unhealthy-and-degraded).

### Memory

Atlas samples the memory of each service's whole process tree every 5 s (on macOS the physical footprint, compressed pages included, as in Activity Monitor) and keeps the last hour (720 samples) per service. Two optional budgets act on it, and a leak watch needs no setting:

```yaml
services:
  web:
    command: bun run dev:web
    memory_warn: 1.5GB          # soft: over it for two samples in a row → `degraded`, nothing is killed
    max_memory: 4GB             # hard: over it for two samples in a row → on_memory_max
    on_memory_max: restart      # restart (default) | notify
```

| Setting | What happens |
|---|---|
| `memory_warn` | Over the budget for **two samples in a row** (~10 s; a build spike is not a state) the service turns `degraded` with the reason `using 2.1 GB, over memory_warn 1.5 GB`. Under it for two samples in a row it goes back to `running` by itself. Must be below `max_memory` (`atlas config check` rejects the reverse). Sizes parse like `max_memory`: `512M`, `1.5GB`, `2048`. |
| `max_memory` + `on_memory_max: restart` (default) | Over the ceiling for two samples in a row, the service is restarted with an alert (`using 5.0 GB (max_memory 4.0 GB), restarting (1/3)`); after 3 such restarts in a run it is stopped and marked `failed`. |
| `max_memory` + `on_memory_max: notify` | Over the ceiling for two samples in a row, Atlas raises one alert and leaves the service running, `degraded` with `using 5.0 GB, over max_memory 4.0 GB` until it drops under it. For services you would rather restart yourself (a database, a long build). |

Precedence with the other `degraded` causes: `unhealthy` beats everything; a failing `ready:` probe beats a repeating error, which beats the memory overrun (the least specific finding: the others say what is broken, this says it is big). While a probe error is the reason, memory dropping never flips the service to `running`; once the probe passes and memory is still over budget, the memory reason is what remains. A service that is not `running` (starting, failed, stopped) is never degraded by memory.

**Trend and leaks.** From the series Atlas derives a `memory_trend`: `rising`, `flat` or `falling` (a least-squares slope over the last 5 minutes, needs ~30 s of data; under ±2 MB/min is `flat`). It also watches the size at the end of every **reload** (a `[bun] reloaded`, `[vite] hmr update`, `✓ Compiled`, `[nodemon] restarting`, … line in the service's output; lines of one change count once) and every **restart**: a healthy dev server returns to about the same size after a reload, a leaking one grows every time. Four cycles in a row without a drop of more than 3 % and at least 64 MB of growth in total raise one alert, `leak suspected: +600 MB over 12 reloads` (again only after 4 more cycles of growth), and the text rides along in the service's note. A suspected leak is a warning, never a state of its own.

Where it shows: the sidebar row (`memory 2.1 GB · rising +42 MB/min`, `budget warn`, the leak), `atlas dev --status` (one `↳` line under a service with something to say), the Atlas Desktop card, and `memory_rss`, `memory_trend`, `memory_trend_mb_min`, `budget_state` and `memory_leak` in the status file and MCP [`atlas_status`](mcp.md#atlas_status); the whole series is MCP [`atlas_metrics`](mcp.md#atlas_metrics).

### depends_on

Two forms. The list form waits until each dependency is `healthy`:

```yaml
depends_on: [database, redis]
# identical to
depends_on: { database: healthy, redis: healthy }
```

The map form picks a condition per dependency:

| Condition | Satisfied when |
|---|---|
| `started` | the dependency's process has been spawned (for command-less services: its port wait has finished, either way) |
| `healthy` (default) | the dependency is `running`: port/`health` probe passed, or its `ready_log` matched |
| `completed_successfully` | the dependency's command exited `0`. The target needs a `command`; it is treated as `oneshot`. |
| `log_ready` | a line matching the dependency's `ready_log` appeared. The target must define `ready_log`. |

```yaml
services:
  migrate:
    command: bun run db:migrate         # exits 0 when done
    depends_on: { database: healthy }
  api:
    command: bun run dev:api
    port: 3001
    ready_log: 'listening on'
    depends_on: { migrate: completed_successfully }
  web:
    command: bun run dev:web
    depends_on: { api: log_ready }
```

Behavior:

- A service spawns only when **all** its conditions hold. Until then the sidebar shows `↳ waiting for migrate (completed_successfully)`.
- If a condition can never be met (the dependency failed, exited non-zero, or gave up restarting), the dependent becomes `failed` with reason `dependency <name> failed`, and the failure cascades down the chain. It never waits forever.
- A dependency that is merely restarting under its [restart policy](#restart-policy) is not a failure; dependents keep waiting.
- A `oneshot` that exits `0` ends as `stopped` (`done`) and counts as OK in [`atlas dev --ci`](cli.md#atlas-dev).

### Restart policy

```yaml
services:
  worker:
    command: bun run worker
    restart: on_failure   # no (default) | on_failure | always
    max_restarts: 5       # default 5, 0 = unlimited
```

| `restart` | Relaunches when the child exits… |
|---|---|
| `no` | never |
| `on_failure` | non-zero or killed; a clean exit `0` just finishes (`exited cleanly`) |
| `always` | on any exit |

- Only exits the child makes **on its own** trigger it. Stopping or restarting from the TUI/MCP, quitting, and services paused by an action's `pause_services` are never auto-restarted.
- Backoff before restart *n* (starting at 0): 1 s, 2 s, 4 s, 8 s, 16 s, then 30 s cap.
- The counter resets after the service stays `running` for 60 s.
- While waiting, the sidebar shows `↳ restarting in 4s (2/5)`; afterwards `↳ restarted ×N`. When the budget is spent the service is `failed` with `gave up after N restarts`.
- Avoid `restart: always` on a one-shot task: it is relaunched after every success.

### Hostnames

Every service has a stable hostname built from the project `name`, the service and the checkout: `<service>.<project>.localhost`. The `primary` service gets the bare `<project>.localhost`. In a linked git worktree the worktree's directory name joins the project label, so two checkouts never share a name: `api.shop--coral.localhost`. Names are lowercased and anything but ASCII letters and digits becomes `-` (`API_v1` gives `api-v1`); a label over 63 characters is shortened with a stable hash, and so is a name whose label another service already has (`dev:2` next to `dev-2`), so two services never share a hostname. `ATLAS_URL_PREFIX` replaces the worktree label, and set to empty it removes it.

```yaml
name: shop
primary: web          # web → shop.localhost
services:
  web: { command: bun run dev, port: auto }
  api: { command: bun run api, port: auto }                 # api.shop.localhost
  docs: { command: bun run docs, port: auto, host: guide }  # guide.shop.localhost
```

`atlas config check` fails when a `host:` takes another service's hostname or `primary` names a service without a `port`. While the [local proxy](cli.md#atlas-dev-proxy) runs (`atlas dev` starts it), these names are the URLs: `http://api.shop.localhost` in the TUI's open key, `atlas_status` and the desktop. `proxy: false` keeps a project on `http://localhost:<port>`.

### Automatic ports

`port: auto` takes the port number out of your hands. The first time a checkout loads, Atlas leases it a port between 20000 and 29999 for that service, starting from a hash of the checkout's path and the service name and skipping ports another checkout holds or something is listening on. The lease lives in `~/.atlas/ports/leases.json`, shared by every project on the machine, and never moves while the checkout exists: a restart, a reload or the next day gives the same port, so open tabs and HMR sockets keep working. Two worktrees of one repository get different ports, so `ATLAS_PORT_OFFSET` does not touch `auto` ports. Deleting the checkout frees its ports on the next lease. Atlas never kills a process to free a port. Any load of the config takes the lease, `atlas config check` included, so the number a check prints is the one `atlas dev` will use.

The port reaches the service as `PORT` (and under `port_env` when set). Servers that ignore `PORT` get it as flags when their command is a plain call (`vite`, `npx astro dev`, `npm run dev` whose script is `vite`): Vite, VitePress and React Router get `--port N --strictPort --host 127.0.0.1`, Astro, Rsbuild and Angular `--port N --host 127.0.0.1`, Expo and React Native `--port N`, Wrangler `--port N --ip 127.0.0.1`. A compound command (`cd web && vite`), or one that already passes `--port` or `--host`, is left as written: add `--port ${self.port}` yourself. Fixed ports are never rewritten. `atlas.local.yaml` can switch one service to `port: auto` or back to a number.

### References between services

A service finds another without a port number written anywhere. In a service's `env:` and `command:`, and in an action's `command:`, `${api.url}` becomes `api`'s address in this run:

| Reference | Value |
|---|---|
| `${api.url}` | what to open: the name through the [local proxy](cli.md#atlas-dev-proxy) while it serves the project, else `http://localhost:<port>` |
| `${api.internal_url}` | `http://127.0.0.1:<port>`, for a server calling another server directly |
| `${api.port}` | the port (an [automatic](#automatic-ports) one too) |
| `${api.host}` | the hostname, `api.shop.localhost` |

`${self.port}` names the service the text belongs to. They work in `health:` and `open_url:` too. Values are filled in when the process starts, so a worktree, a reload or the proxy changes them with no edit; `${HOME}` and other shell variables are left to the shell (a reference always has a dot). Every service also gets `ATLAS_URL_<SERVICE>` and `ATLAS_INTERNAL_URL_<SERVICE>` for each service with a port (`api-gateway` gives `ATLAS_URL_API_GATEWAY`), and its own as `ATLAS_URL`; a value you set in `env_files` or `env:` wins. `atlas config check` fails on a reference to an unknown service (with a suggestion), an unknown field, or a service without a port. Two services whose names differ only in punctuation (`api_v1`, `api-v1`) would share one variable, so neither gets it and the check warns; `${api_v1.url}` still reaches each.

```yaml
services:
  api: { command: bun run api, port: auto }
  web:
    command: bun run dev --port ${self.port}
    port: auto
    env:
      VITE_API_URL: ${api.url}
```

An existing file that writes another service's port by hand (`API_URL: http://localhost:3001` while `api` has `port: 3001`) gets a `config check` warning for each such value: the value does not follow `api` when its port changes (`port: auto`, a worktree's offset, which shifts only a value that is exactly a port). `atlas config migrate` rewrites each one to `localhost:${api.port}`: the same text today, and it follows from then on. It edits the file in place, so comments and layout stay, and keeps an edit only when the file reads back with that one value changed and equal once the reference is filled in; a value inside an inline `{ … }` mapping is reported for you to quote. Choosing `${api.url}` (through the proxy) or `${api.internal_url}` instead is yours: only you know whether a browser or a server reads the value.

### Remote services

A heavy service (a database, an AI runtime, a video studio) can run on a beefier machine while the rest of the stack runs locally:

```yaml
services:
  db:
    port: 5432                                     # what the local stack connects to
    remote: { ssh: dev-box, port: 5432 }           # where it really listens, seen from dev-box
  ai:
    port: 8000
    remote: { ssh: me@gpu.lan, port: 8000, host: 127.0.0.1 }
    health: http://localhost:8000/health           # probed through the forward
```

- Atlas runs no local copy. Its process is `ssh -N -L <port>:<host>:<remote port> <ssh>` with `BatchMode=yes` (key auth only: it never prompts), `ExitOnForwardFailure=yes` (a taken local port is a failure, not a silent no-op) and keepalives that notice a dead link within about 45 s.
- It is an ordinary service otherwise: state, the port probe, logs (ssh's output is the service log), `depends_on`, profiles, MCP. The forward's local port follows Atlas Desktop's per-worktree port offset.
- A dropped connection is the normal way a forward ends, so without an explicit `restart:` it restarts `always` (backoff and `max_restarts` as usual).
- The port probe only proves the forward is up; add a `health` URL (or a `ready` probe) to know the remote service itself answers.
- `ssh` and `host` must be plain words (no spaces, never starting with `-`): they go on an ssh command line.

## routes

A backend Atlas does not start still gets a name: a compose container (Mailpit, Grafana, MinIO's console), a tool someone runs by hand (Storybook), a desktop app with a local port.

```yaml
routes:
  mailpit: 8025
  grafana: 3000
```

Each entry is addressable like a service with that port: `mailpit.shop.localhost` through the [local proxy](cli.md#atlas-dev-proxy), `${mailpit.url}` in a service's `env:` or `command:`, `ATLAS_URL_MAILPIT` in every service, `atlas dev url mailpit`, and the `routes` list of `atlas_status`. A route has no state (Atlas does not run it): when nothing listens, the proxy's `502` says so. A route may not share a service's name. A service already gets its name from its `port`, compose-backed and `remote:` ones included; `routes:` is for what has no service block. For a name outside any project, use [`atlas dev proxy alias`](cli.md#atlas-dev-proxy).

## profiles

Named groups of services, selected with `atlas dev --profile NAME` (repeatable; profiles and positional `SERVICE`s are unioned):

```yaml
profiles:
  backend: [server, worker]
  front: [web]
```

```text
atlas dev --profile backend                    # server, worker + their depends_on (migrate, database, redis…)
atlas dev --profile backend --profile front    # union
atlas dev --profile front --no-deps            # web only
```

- Members must be names under `services:`; anything else is a config error with a "did you mean" hint (`profiles.backend[0]: unknown service 'servr' (did you mean 'server'?)`).
- A selection always includes the transitive [`depends_on`](#depends_on) of its members (infra such as `database` only when something selected needs it); `--no-deps` drops that. Services left out are shown `off` and can be started by hand. Details and exit codes: [`atlas dev` › Selecting services](cli.md#selecting-services).
- Without `--profile` / `SERVICE`, every service starts: profiles never change the default run.
- `atlas.local.yaml` can add or replace profiles by name (see [Local overrides](#local-overrides-atlaslocalyaml)).

## infra

```yaml
infra:
  compose_file: packages/infra/dev/compose.yml   # relative to the project root
```

| Field | Type | Description |
|---|---|---|
| `compose_file` | string, **required** | Compose file. Atlas runs `docker compose -f <file> up -d` (waiting up to 15 s for the docker daemon, one retry on failure) before starting app services. |

If compose fails, Atlas raises a critical alert (`docker`), marks command-less services with a port as `failed`, and still starts the app services. Quitting Atlas does **not** run `docker compose down`; see [Runtime](runtime.md#stopping).

## tunnel

```yaml
tunnel:
  enabled: false
  local_port: 54320
  remote_host: localhost
  remote_port: 5432
  ssh_host: prod-db          # entry in ~/.ssh/config
  keepalive_interval: 15
  keepalive_max: 3
  reconnect_cooldown: 30
```

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `true` | `false` keeps the block but turns the tunnel off. |
| `local_port` | integer | **required** | Local port forwarded. |
| `remote_host` | string | **required** | Host on the remote side. |
| `remote_port` | integer | **required** | Port on the remote side. |
| `ssh_host` | string | **required** | SSH host alias. |
| `keepalive_interval` | integer | `15` | `ServerAliveInterval` (seconds). |
| `keepalive_max` | integer | `3` | `ServerAliveCountMax`. |
| `reconnect_cooldown` | integer | `30` | Seconds between reconnect attempts. |

When the block is present and `enabled` is not `false`, Atlas opens the tunnel **at boot, in the background** (the UI never waits for it):

```
ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=<keepalive_interval> \
    -o ServerAliveCountMax=<keepalive_max> -o BatchMode=yes \
    -L <local_port>:<remote_host>:<remote_port> <ssh_host>
```

- `BatchMode=yes`: ssh never prompts, so a missing key or unknown host key fails fast instead of corrupting the TUI. Make sure `ssh <ssh_host>` works non-interactively (agent loaded, host key accepted) before enabling.
- The tunnel is **ready** when `local_port` accepts a TCP connection (up to 15 s).
- ssh runs in its own session (`setsid`, stdin `/dev/null`); its stderr goes to the `tunnel` log tab and `.logs/tunnel.log`.
- Health runs every second. If ssh dies or the local port stops answering, Atlas reconnects with exponential backoff: 5 s, 10 s, 20 s, … capped at `reconnect_cooldown` seconds. A change of default gateway (switching Wi-Fi/VPN, macOS) reconnects immediately.
- If the tunnel cannot come up, Atlas raises a **critical alert** named `tunnel` whose message ends with ssh's last stderr line (once per failure episode, not on every retry).
- If something already accepts connections on `local_port` and Atlas did not start it, Atlas uses it as is and never kills it. Atlas never kills by port.
- State appears in the sidebar **TUNNEL** block, `atlas dev --status`, `.logs/.tui-status.json` and MCP `atlas_status` (`tunnel: {state, local_port, ssh_host}`, `null` when no tunnel is running). See [Runtime](runtime.md#ssh-tunnel).

With `enabled: false` the block stays configured but nothing starts at boot; an action with [`open_tunnel: true`](#actions) starts it on demand.

On exit the tunnel is closed (SIGTERM to the ssh Atlas started) unless you turned off **Kill tunnel on exit** with `t` in the TUI; then it is left running and recorded in `.logs/.tunnel.pid` so the next start can reuse it. `--headless` and `--ci` always close it.

## actions

Custom commands bound to a key, shown in the help view (`?`) and the command palette (`:`).

```yaml
actions:
  - key: c
    label: Run check
    command: bun run check

  - key: u
    label: DB refresh local
    command: bun run db:refresh-local
    pause_services: [server, worker]

  - key: R
    label: Reset local DB
    command: bun run db:reset
    confirm: "This wipes the local database. Continue?"
```

| Field | Type | Default | Description |
|---|---|---|---|
| `key` | single character | **required** | Case-sensitive. Must not be a [built-in key](tui.md#key-bindings), a service `open_key`, or used by another action. |
| `label` | string | **required** | Name in help, palette, sidebar, toasts, and what [MCP](mcp.md) matches (case-insensitively). |
| `command` | string | **required** | Run with `sh -c` in the project root, with `env_files` applied. |
| `confirm` | string | none | Show a confirmation modal (title = `label`, body = this text) before running, from any trigger. `Enter`/`y` runs, `Esc`/`n` cancels. With `pause_services` the modal adds a `Pauses: web, api` line. Over MCP the action is refused until the call passes `confirmed: true`. |
| `pause_services` | string list | `[]` | Services stopped (state `suspended`) before the command runs and restarted when it finishes. Only services that are `running` or `starting` when the action starts are paused, and only those are restarted; one you had stopped stays stopped. |
| `session` | bool | `false` | Open a dedicated interactive tab streaming stdout/stderr, with stdin attach. See [sessions](tui.md#sessions-and-attach). |
| `input_map` | map string→string | `{}` | Session only: when attached, pressing a key sends the mapped string to stdin instead of the key itself. |
| `platform` | `ios` \| `android` | none | Session only: show a device picker first and inject [mobile settings](#mobile). |
| `device_id` | string | none | Pin a simulator name or adb serial; skips the picker. E.g. `"iPhone 16 Pro"`, `"emulator-5554"`. |
| `host_mode` | `auto` \| `lan` \| `simulator` | `auto` | Session actions with a `platform`: which host the dev server advertises to the device. Atlas sets `TAURI_DEV_HOST` and `ATLAS_DEV_HOST` in the session's environment (a variable you already set via `env_files`, a service `env:` or your shell is kept). `simulator` → `127.0.0.1`. `lan` → the LAN IPv4 of the default-route interface (falls back to `127.0.0.1` if it cannot be determined). `auto` → `lan` when the selected device is physical (iOS: a `devicectl` device; Android: any serial not starting with `emulator-`), else `simulator`. See [host_mode](#host_mode). |
| `heavy` | bool | `false` | Run the command through the machine-wide [heavy-job queue](cli.md#atlas-work-run---heavy) (`atlas work run --heavy --label <label> -- <command>`): at most N heavy jobs run at once on the whole machine, whichever project, worktree or agent started them (default `min(cores / 2, GB of memory / 8)`), the rest wait in order and the sidebar operation shows the wait. Use it for actions that build, run test suites or benches. Works for session actions too. Needs an atlas that has the queue (this key is rejected by older versions: a repo that must work with any installed atlas calls a wrapper script instead, as this repo's `scripts/heavy.ts` does). |
| `cache` | map | none | Cache the action's result machine-wide ([`atlas work run --cache`](cli.md#task-cache-atlas-work-run---cache-atlas-machine-cache)): an identical run (same command, same bytes in `inputs`, same `env` values and `tools` versions) restores `outputs`, replays the log and runs nothing; only a successful run is stored. Keys: `inputs` (globs relative to the project root, `.gitignore` respected, uncommitted edits count; omit = every file git would not ignore), `outputs` (files or folders inside the project, restored on a hit), `env` (variable names whose values join the key), `tools` (programs whose `--version` joins the key). Combines with `heavy`. Unknown keys are config errors. |
| `group` | string | none | Label that groups actions: the help overlay (`?`) lists ungrouped actions first, then each group in order of first appearance under a header; the command palette (`:`) prefixes grouped actions with `Group ›` (and also matches the group name when you search). An empty string counts as ungrouped. |
| `open_tunnel` | bool | `false` | Before the command runs, make sure the [`tunnel`](#tunnel) is up: it is started on demand even with `tunnel.enabled: false`, waiting up to 15 s (the sidebar operation shows `opening tunnel…`). If it cannot come up, the action **fails with the reason and the command does not run**. A tunnel the action had to open on demand is **closed when the action finishes**, success or failure (if several `open_tunnel` actions overlap, the last one closes it; a tunnel that was already up, e.g. `enabled: true`, is left alone). Requires a `tunnel:` block, otherwise the config is rejected (`actions[N].open_tunnel`). |

Behavior of a non-session action:

- While it runs, the sidebar shows an **OPERATIONS** block: spinner, label, elapsed `mm:ss`, last output line. Success clears it; failure keeps `✗` and the last line until the next run or 30 s.
- Triggering the same action while it is still running is ignored ("already running").
- When it finishes, paused services are restarted (success or failure).
- `atlas dev --headless` can run actions via MCP but not actions with a `platform` (they need the TUI device picker).

### host_mode

For session actions with a `platform`, Atlas decides which host address the dev server should advertise and exports it as `TAURI_DEV_HOST` and `ATLAS_DEV_HOST` (use whichever your tooling reads, e.g. `vite --host $ATLAS_DEV_HOST`):

| `host_mode` | Value |
|---|---|
| `simulator` | `127.0.0.1` |
| `lan` | LAN IPv4 of the default-route interface. macOS: `route -n get default` → interface → `ipconfig getifaddr <if>`. Linux: the `src` of `ip route get 1.1.1.1`. Falls back to `127.0.0.1` if it cannot be determined. |
| `auto` (default) | `lan` when the selected device is physical, otherwise `simulator`. iOS: a device listed by `xcrun devicectl` is physical, a `simctl` simulator is not. Android: a serial starting with `emulator-` is an emulator, anything else is hardware. A device Atlas cannot classify (or none selected) is treated as a simulator. |

The lookup runs off the async runtime. A variable already set by you (`env_files`, a service `env:`, or the environment Atlas was started from) is never overridden; the other one is still set.

## mobile

Settings for `platform:` actions. They are secrets-adjacent, so keep them in `atlas.local.yaml`.

```yaml
mobile:
  ios:
    team_id: A6FCTW4KP6        # exported to the action as APPLE_DEVELOPMENT_TEAM
    bundle_id: com.example.app # optional override
  android:
    keystore: ~/.android/debug.keystore
```

| Field | Type | Description |
|---|---|---|
| `mobile.ios.team_id` | string | Apple Developer Team ID. Exported as `APPLE_DEVELOPMENT_TEAM` to iOS session actions. |
| `mobile.ios.bundle_id` | string | Bundle identifier override. |
| `mobile.android.keystore` | string | Keystore path for signing. |

Only `team_id` is read by Atlas today (to set `APPLE_DEVELOPMENT_TEAM`); the other fields are validated and kept in the config.

## env_files

```yaml
env_files:
  - .env
```

Dotenv-style files (paths relative to the project root), loaded in order (later wins), injected into every service and every action/session. Missing files are skipped silently. Supported syntax: `KEY=VALUE`, `export KEY=VALUE`, single or double quotes, `#` comments (full-line, or trailing after a space on unquoted values), blank lines, `=` inside values.

`env_files` is only valid in `atlas.yaml`; `atlas.local.yaml` cannot set it.

Atlas does **not** scrub the environment it inherits (there is no allowlist): every variable of the shell that started Atlas reaches services and actions. `env_files` rank **above** the inherited environment, so a key defined in both comes from the file. Variables you want to force off (e.g. `MASTRA_SKIP_DOTENV`) must be set explicitly in a service `env:`.

## worktree

```yaml
worktree:
  shared: [.env, node_modules]   # dirs symlinked, files copied from the main checkout
  seed: [node_modules, target]   # heavy dirs cloned copy-on-write before setup (omit = detect, [] = off)
  setup: 'bun install && {{action: Build web}} && bun run db:migrate'
  package_store: true            # bun/pnpm install from one machine-wide store (default; false = off)
  archive: docker compose -p "$ATLAS_WORKSPACE_NAME" down
  setup_timeout: 600             # seconds (default 600)
```

Used by Atlas Desktop when it creates or deletes a git worktree of this repo. `setup` runs with `sh -c` in the new worktree, in a terminal tab named "Setup"; `archive` runs before deletion. Both get `ATLAS_ROOT_PATH` (main checkout), `ATLAS_WORKTREE_PATH`, `ATLAS_WORKSPACE_NAME` and `ATLAS_PORT_OFFSET`.

### Seeding (`seed`)

A new worktree starts with no `node_modules` and no `target/`, so `setup` reinstalls and rebuilds everything (a cold `target/` is 2 to 4 GB and about 100 000 files). With `seed`, Atlas clones those directories from the main checkout **before `setup` runs**, so `bun install` and `cargo build` only do the difference.

- **What is seeded.** Omitted: detected from the repo root, `node_modules` with a `package.json`, `target` with a `Cargo.toml`. A list names exactly those directories (relative paths, no `..`); `seed: []` turns it off. A directory the main checkout lacks, or the new worktree already has (git checked it out, or `shared` linked it), is left alone. `shared` wins over `seed` for the same path.
- **Not seeded: Python virtualenvs.** A virtualenv is not relocatable: `bin/*` shebangs and `pyvenv.cfg` hold the absolute path of the main checkout, so a clone would keep running the main checkout's interpreter and `site-packages` (the worktree's editable installs would silently go unused). Any listed directory with a `pyvenv.cfg` (`.venv`, `venv`, a custom name) is refused with a visible note, and `.venv` is never auto-detected. Recreate it in `setup` (`uv sync`, `python -m venv .venv && pip install -e .`).
- **`node_modules`.** The entries of `node_modules/.bin` are relative symlinks and survive the clone. Some tools keep absolute paths in caches inside it (for example `node_modules/.cache`, `.vite`, `.astro`, Babel/webpack/ESLint caches keyed by path) and native addons built in place may embed the source path: these are rebuilt or invalidated by the first run in the worktree, at worst costing that tool's cold start; list `node_modules` out of `seed` if one misbehaves.
- **How.** A copy-on-write clone: `clonefile(2)` on macOS (APFS), `FICLONE` per file on Linux (btrfs, XFS with reflink, bcachefs). The blocks are shared until one side writes, so it takes milliseconds and no disk, and writing the worktree never changes the main checkout (Atlas never hardlinks a tree: a write would reach the source). On macOS the seeded `target` and `node_modules` get a `.metadata_never_index` file, so Spotlight does not index them.
- **When it cannot clone** (another volume, ext4, tmpfs, Windows: block cloning on ReFS is not attempted), the directory is **skipped, never copied in full**, and the progress line and the ready toast say so. Remote (SSH) checkouts are not seeded.
- **Cargo.** A plain clone of `target/` is **not** safe: Cargo names a build unit the same in both checkouts and then trusts modification times ([cargo#12516](https://github.com/rust-lang/cargo/issues/12516)), so a build made in the main checkout after the worktree was created looks fresh there and the worktree runs the main checkout's code, without a warning. Atlas therefore removes from the clone, before it appears in the worktree, the build units and final binaries of every local package (workspace members and path dependencies, from `cargo metadata --offline` and `Cargo.lock`; the worktree's lock file is never changed, and one that is out of date means no seeding) and `incremental/`. Registry and git dependencies, the expensive part, are reused. The first build compiles only your own code. Files you keep in `target/` stay. When Atlas does not recognise the layout of `target/`, or `cargo metadata` fails, it does not seed `target/` and says why. The clone owns its blocks, so deleting the main checkout later breaks nothing. Never share one `CARGO_TARGET_DIR` or `build.build-dir` between worktrees: the same wrong-binary risk applies.
- **Timing.** The progress step `seed` carries `cloned … in N ms`; when the Setup terminal ends, a toast adds `setup N s`. The same numbers are in the `worktree://progress` `done` payload (`seed: {seeded, skipped, ms}`).

### Cached steps in `setup`

A `{{action: <label or key>}}` in `setup` is replaced by that action's command from `actions:`. When the action has a [`cache:` block](#actions) the step runs through `atlas work run --cache`: a new worktree whose input files have the same bytes as one that already built **restores the outputs from the task cache and runs nothing**. The cache key ignores the directory, so the main checkout's build serves every worktree until the sources differ.

```yaml
actions:
  - key: b
    label: Build web
    command: bun run build
    cache: { inputs: ['src/**', bun.lock], outputs: [dist] }
worktree:
  setup: 'bun install && {{action: Build web}}'   # quote it: `: ` starts a mapping in a plain YAML scalar
```

An action without `cache:` is spliced as its plain command (still behind the heavy queue when `heavy: true`). A reference that names no action label or key is a config error (`atlas config check`), so a typo never leaves a half-made worktree.

### Package store (`package_store`)

While `setup` runs, a bun or pnpm project installs from one machine-wide store under `~/.atlas/pkgstore` (`ATLAS_PKGSTORE_DIR` moves it): `BUN_INSTALL_CACHE_DIR` for bun, `npm_config_store_dir` (pnpm's `store-dir`) for pnpm. A package is downloaded and unpacked once; every worktree's `node_modules` is cloned or hardlinked out of it by the package manager. The manager is detected from `bun.lock`/`bun.lockb` or `pnpm-lock.yaml`; npm and yarn are left alone, and a store variable already in your environment wins. `package_store: false` turns it off. Local checkouts only.

**Vite and "outside of Vite serving allow list".** `package_store` does not cause it. With bun's default layout and with pnpm, every `node_modules/<dep>` ends up inside the checkout (cloned or hardlinked out of the store). The symlinks that leave the project come from bun's `install.globalStore = true` (a `~/.bunfig.toml` or project `bunfig.toml` setting): `node_modules/.bun/<dep>` then links into `<cache>/links/`, which is `~/.bun/install/cache` normally and `~/.atlas/pkgstore/links` while `package_store` sets `BUN_INSTALL_CACHE_DIR`. Vite resolves those links to real paths and refuses files outside its workspace root. Allow the store in the project's Vite config (Astro takes the same `vite` block):

```ts
// vite.config.ts (astro.config.mjs: vite: { server: { fs: { allow: [...] } } })
import { homedir } from "node:os";
import { join } from "node:path";

export default {
  server: {
    fs: {
      // the project itself, plus the package store `node_modules` links into
      allow: [".", join(homedir(), ".atlas", "pkgstore"), join(homedir(), ".bun", "install", "cache")],
    },
  },
};
```

Or turn `globalStore` off for the project (`[install]` `globalStore = false` in its `bunfig.toml`), or set `package_store: false`, so `node_modules` stays self-contained.

### How fast is a new worktree

`cargo test -p atlas-cli --test worktree_fast_start -- --nocapture` creates real `git worktree add` worktrees of a fixture repository (1 500-file `node_modules`, a 1.5 s stand-in build as a cached action) and prints the time to ready. Measured on an Apple M-series Mac, APFS: **cold 1.68 s** (install and build run), **warm 47 ms** (`node_modules` cloned in 13 ms, build restored from the cache in 8 ms). The stand-ins are fixed costs, so these prove the mechanism, not bun's or cargo's own times: with a real project the warm path is the package manager's incremental pass plus whatever is not cached. The issue's acceptance bound (an issue:start-like flow under 30 s) is asserted by that test, which also runs where the file system cannot clone (the seed is then skipped and only the cache saving counts).

### Port offset

Each worktree made by Atlas gets a port offset (100, 200, …), kept in `~/.atlas/desktop/projects.json`; any `atlas` command in that checkout applies it, and `ATLAS_PORT_OFFSET` overrides it. With an offset `N`, atlas adds `N` to every service `port`, to `tunnel.local_port`, to every service `env` value equal to some service's port, and to `:<port>` in `open_url`/`health`. `port: auto` services keep their own lease and are not shifted. Try it: `ATLAS_PORT_OFFSET=100 atlas config check`. The TUI title shows `ports +N`. Two worktrees without an offset share a fixed port and the second server cannot bind it; a crew server gives each task whose profile lists services an offset of its own ([A crewmate's own dev environment](crew.md#a-crewmates-own-dev-environment-and-the-review-of-its-task)).

## affected

The project's own answer to "what does this change affect?", read by the MCP tool [`atlas_affected`](mcp.md#atlas_affected) so an agent runs the tests, routes and builds a change can break instead of the whole suite. Three forms, all optional ([`checks`](#checks) is also what [`atlas work check`](cli.md#atlas-work-check) runs); without the block `atlas_affected` falls back to the actions whose [`cache.inputs`](#actions) match the changed files.

```yaml
affected:
  command: bun scripts/affected.ts --json   # a plugin: changed files on stdin, JSON on stdout
  rules:                                    # or declare the graph inline
    - match: ['crates/atlas-core/**']
      tasks: [Run checks]                   # action labels
      tests: ['cargo test -p atlas-core']
      routes: [/docs]
      builds: [site]
```

| Key | Type | Description |
|---|---|---|
| `command` | string | Run with `sh -c` in the project root (`cmd /c` on Windows). It receives the changed files on stdin, one per line, relative to the project root, and prints JSON `{"tasks": [], "tests": [], "routes": [], "builds": []}` to stdout (every key optional, each a list of strings; other keys are ignored). A non-zero exit or output that is not that JSON is an error returned to the agent, never a silent fallback. Wins over `rules`. |
| `rules` | list | `match` (globs relative to the project root, `**` crosses folders; at least one), and any of `tasks` (must be an action `label`, case-insensitive), `tests`, `routes`, `builds`. A rule applies when any changed file matches any of its globs; the answer is the union of the matching rules, without duplicates, in file order. |

#### checks

The project's checks, said once. [`atlas work check`](cli.md#atlas-work-check) runs the ones a change reaches, and `atlas_affected` answers from them when there is no `command` or `rules` (`tasks` are their ids, `tests` their commands).

```yaml
affected:
  checks:
    - id: web
      run: bun test apps/web
      match: ['apps/web/**', 'package.json', 'bun.lock']
      needs: [node_modules]
      setup: bun install
    - id: api
      run: cargo nextest run -p api
      match: ['crates/api/**', 'Cargo.toml', 'Cargo.lock']
      heavy: true
      budget: 120
  ignore: ['**/*.md', 'LICENSE']
```

| Key | Type | Description |
|---|---|---|
| `id` | string | Unique name: letters, digits, `.`, `_`, `-`. |
| `run` | string | Shell command, run in the project root. Exit 0 passes. |
| `match` | list | Globs relative to the project root; a changed file matching one reaches the check. At least one. |
| `heavy` | bool | Waits its turn in the machine-wide queue of [`atlas work run --heavy`](cli.md#atlas-work-run---heavy). |
| `volatile` | bool | Reads the network or the clock: it is never skipped for having passed before. |
| `budget` | seconds | Over it (the wait for the queue aside) the check still passes, and the run says so with `check.over_budget` and the time; for nextest and bun output the five slowest tests are named. |
| `writes` | bool | It changes files of the tree while it runs: it starts when every other check is done, and never beside another. |
| `needs` | list | Paths that must exist. One missing gives `check.cannot_run`, not a failure. So does a command that is not found (exit 127). |
| `setup` | string | The command that makes this machine able to run the check, shown with `check.cannot_run`. |

`affected.ignore` is a list of globs no check reads. A changed path that no check matches and `ignore` does not name runs **every** check, as does a change outside the project's folder. `atlas work check` reads this block from `atlas.yaml` only: `atlas.local.yaml` cannot change what a proof covers.

A project whose list is computed declares no `checks`: its `command` prints them, as `"checks": [{"id", "run", "why", "heavy", "volatile", "writes", "needs", "setup", "budget"}]` (`id` and `run` required) beside the other keys. `atlas work check` runs that list, already chosen for the files on stdin, and appends the argument `--all` to the command when everything must run. The same rules as above apply to what it prints (`check.bad_config`), and declaring both is refused. An answer without `checks` changes nothing.

Unknown keys are config errors; so are a rule without `match`, a glob that does not parse, a blank `command` and a `tasks` entry that names no action. `affected` is only valid in `atlas.yaml`. This repository declares `affected: { command: bun scripts/check-changed.ts --json --stdin }`: the plan `bun run check:changed` would run for the files on stdin, as JSON, without running it.

## land

How [`atlas work land`](cli.md#atlas-work-land) ends a proven change. It is read from the base branch's `atlas.yaml`, so a change cannot decide how it lands itself.

```yaml
land:
  how: merge
  merge: gh pr merge {pr} --squash --match-head-commit {head}
  generated:
    'i18n/**/lock.json': bun run i18n:fix
```

| Key | Type | Description |
|---|---|---|
| `how` | `ready` (default), `push`, `merge` | `ready` pushes the proven branch and leaves it for a person. `push` is for repositories without pull requests: it fast-forwards the base, never with force. `merge` runs `merge`. |
| `merge` | string | Command of `how: merge`, with `{pr}`, `{branch}` and `{head}` (default shown above). Its refusal is the landing's, with its words. |
| `generated` | map | Glob of generated files to the command that writes them. A merge conflict in such a file is not a person's to solve. The commands run after the base is merged in; for a conflicted file the command runs once per file, with its path in `ATLAS_LAND_FILE` and its conflict markers in place, so it can rewrite the whole file or only the conflicting lines. A marker left over is a conflict like any other. `ATLAS_LAND_FILE` is unset when there is no conflict in the command's files. |

The landing worktree is prepared like a new one: the [`worktree`](#worktree) seed and `setup` run before the checks.

## agents

What an AI agent may do through the [MCP control tools](mcp.md#agent-permissions-and-audit) (`atlas_restart_service`, `atlas_stop_service`, `atlas_start_service`, `atlas_run_action`, `atlas_up`, `atlas_reload`, `atlas_share`). Without an `agents:` block nothing is restricted, except `atlas_share`. The one-line read-only switch:

```yaml
agents:
  control: deny
```

| Key | Value | Meaning |
|---|---|---|
| `control` | `allow` \| `deny` | Default for every control tool that has no entry of its own. |
| `restart_service`, `stop_service`, `start_service` | `allow`, `deny`, `{ allow: [services] }` or `{ deny: [services] }` | Per tool. A list names services: `allow` admits only those, `deny` refuses only those. |
| `run_action` | same | Lists name actions by key or label (case-insensitive), whichever the agent used. |
| `up`, `reload` | `allow` \| `deny` | `atlas_up` (start the stack in the background) and `atlas_reload` (re-read `atlas.yaml`). Whole-stack tools: no lists. Allowed unless `control: deny` or this entry says otherwise. |
| `chat` | `allow` \| `deny` | `atlas_chat_send`, `atlas_chat_queue` (changing it) and `atlas_chat_stop`: drive the [project chats](cli.md#atlas-chat). Allowed unless `control: deny` or this entry says otherwise. No entry lets an agent answer a permission request. |
| `share` | `allow`, `deny`, `{ allow: [services] }` or `{ deny: [services] }` | `atlas_share`: a public URL to a service. **Denied unless this entry allows it**, whatever `control:` says, because the URL puts the service on the internet. Closing a share is always allowed. |

`stop_gate: false` turns off the [stop gate](agents.md#the-stop-gate), which is on for a project that declares checks. An `atlas` older than the gate refuses the key.

`guard` is not about MCP: it sets what the [agent guard](contributing.md#agent-guards) (`atlas hook`) refuses of an agent's own commands and edits. `default` refuses what would lose somebody's work; `strict` also refuses writes outside the agent's own worktree, pushes to protected branches and merges. Without the key the level is `default`, except in a repository that trusts a guard of its own ([details](contributing.md#agent-guards)). An `atlas` older than the native guard refuses the key.

```yaml
agents:
  guard: strict
```

Precedence: the tool's own entry, then `control`, then allow. An empty `allow: []` refuses everything for that tool; an empty `deny: []` refuses nothing.

```yaml
agents:
  control: deny
  restart_service: { allow: [worker, web] }   # may restart these two, nothing else
  run_action: { deny: [Reset local DB] }      # overrides control: deny for run_action: all actions except this one
```

Read-only tools (status, logs, config, wait for ready) are never restricted, and neither are you: the TUI, Atlas Desktop and the CLI ignore the policy. Atlas dev enforces it on the control socket, so every MCP client is covered; a refused call returns `this project's atlas.yaml denies agents restart_service on api: ask the developer to run it, …`. Every call, allowed or not, is recorded in `.logs/atlas-audit.log`.

`agents:` is only valid in `atlas.yaml`; `atlas.local.yaml` cannot set or loosen it (it is reported as an unknown field). The policy is read when `atlas dev` starts; `atlas_reload` applies the rest of the file but never a changed `agents:` block (it reports `needs_restart: ["agents"]`). A misspelled key (`restart_servce`) is a config error, never a silently open project; `atlas config check` reports it.

## Local overrides (`atlas.local.yaml`)

`atlas.local.yaml` is merged over `atlas.yaml` at load time. Commit `atlas.yaml`; gitignore `atlas.local.yaml`.

```yaml
name: myapp-local
pre_command: ""                  # skip dependency install on this machine

services:
  web:
    port: 3002
  redis:
    enabled: false

tunnel:
  ssh_host: my-personal-alias

actions:
  - key: S                       # replaces the action with key S, or adds it
    label: Seed (local fixtures)
    command: cd apps/api && bun run db:seed:local

mobile:
  ios:
    team_id: A6FCTW4KP6
```

What can be overridden:

| Key | Merge rule |
|---|---|
| `name` | replaces |
| `pre_command` | non-empty replaces; `""` disables; omitted keeps the base |
| `pre_command_when` | replaces |
| `services.<name>` | any field of the service, with the same types and checks as `atlas.yaml` (a typo is still an unknown key): each key replaces the project's, except `env:`, which merges per variable, so a machine adds `DEBUG: "1"` without restating the shared ones. Entries for services not in `atlas.yaml` are ignored. |
| `tunnel` | field-by-field; ignored if `atlas.yaml` has no `tunnel` |
| `infra` | replaces the whole block |
| `profiles` | merged by name: same name replaces that profile's list, a new name is added. Members are validated against the merged `services` |
| `actions` | merged by `key`: same key replaces the action, new key is appended |
| `mobile.ios`, `mobile.android` | each replaces the base section |

Only in `atlas.yaml`: `primary`, `proxy`, `routes`, `worktree`, `land`, `affected`, `agents`, `deploy`, `env_files`. In `atlas.local.yaml` they are reported as unknown fields.

## Validation

Atlas validates both files before doing anything (`atlas dev`, `--headless`, `--ci`, and `atlas mcp`'s config tool all fail with the same messages):

```text
$ atlas config check
3 config errors:
  atlas.yaml: services.web.helth: unknown field (did you mean 'health'?)
  atlas.yaml: services.web.depends_on.dbb: unknown service 'dbb' (did you mean 'db'?)
  atlas.yaml: services: dependency cycle: api -> web -> api
```

`atlas config check [--dir <path>]` prints `OK: <path>/atlas.yaml is valid` and exits `0`, or prints every error and exits `1`. Checks:

- unknown field at any depth, with a suggestion by edit distance
- wrong types or missing required fields (reported as a single parse error)
- `depends_on` targets exist, no self-dependency, no cycles
- `log_ready` needs `ready_log` on the target; `completed_successfully` needs a `command` on the target
- `ready_log` is a valid regex
- `ready` sets exactly one of `http` or `command`
- enabled services have unique `port`s (disabled services hold no port)
- every `profiles` member is a known service
- references (`${api.url}`) name a service that exists and has a port
- a `host:` or a route does not take another service's name, and `primary` has a `port`
- `autostart: on_request` has a `port`, and `idle_stop` goes with it
- `remote:` has a `port` and no `command`
- `open_tunnel` has a `tunnel:`
- action `key`s are unique and do not clash with built-in keys or a service `open_key`; an `open_key` must not be a built-in key either

Built-in keys (never usable as `open_key` or action `key`): `0-9 j k g G f v V E M L P q r s S t m i ? : / n N W T J z D [ ] { } -`.

## JSON Schema (editor autocomplete)

`atlas init` writes this as the first line of `atlas.yaml`; add it to an existing file (works with the YAML language server, the VS Code YAML extension and any agent that reads it):

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
```

The site serves the schema of the latest release. To pin the schema of the `atlas` you have installed (a newer or older build), write it to a file and point the line at that instead:

```bash
atlas config schema > .atlas.schema.json   # then: # yaml-language-server: $schema=.atlas.schema.json
```

## Full example

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
name: shop
pre_command: bun install
env_files: [.env]

infra:
  compose_file: packages/infra/dev/compose.yml

services:
  database:
    port: 54321
    hide_logs: true
    critical: true
    critical_help: "Start OrbStack, then retry"

  redis:
    port: 63790
    hide_logs: true

  migrate:
    command: bun run db:migrate
    oneshot: true
    depends_on: { database: healthy }

  server:
    command: bun run dev:server
    port: auto
    health: http://localhost:${self.port}/health/live
    ready: { http: /health/ready }
    on_unhealthy: restart
    depends_on: { migrate: completed_successfully, redis: healthy }
    restart: on_failure
    open_key: a

  web:
    command: bun run dev:web
    port: auto
    env: { API_URL: "${server.url}" }
    depends_on: { server: healthy }
    open_key: w

  worker:
    command: bun run dev:worker
    restart: always
    max_restarts: 0

profiles:
  backend: [server, worker]
  front: [web]

actions:
  - key: c
    label: Run check
    command: bun run check
  - key: u
    label: DB refresh local
    command: bun run db:refresh-local
    pause_services: [server, worker]
    confirm: "Drops and recreates the local database. Continue?"
```
