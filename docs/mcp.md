---
title: "MCP"
description: "The MCP tools an agent calls: start the stack, read status and logs, restart a service, wait until ready. Client setup and permissions."
---

# MCP server for AI agents

`atlas mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server over stdio. It lets an agent (OMP, Claude Code, Codex, Cursor, …) see your dev environment the way you do in the TUI: service states, logs, config. It can also restart, stop and start services and run your `atlas.yaml` actions.

- Protocol: JSON-RPC 2.0, newline-delimited, MCP revision `2025-11-25` (also accepts `2025-06-18`, `2025-03-26`, `2024-11-05`). Capabilities: tools, resources (`atlas://status`, `atlas://config`, template `atlas://logs/{service}`), prompts (`diagnose <service>`, `add-service <name> <command> [port]`, `status`; OMP shows them as `/atlas:<name>`).
- Zero setup beyond registering the command: `atlas mcp` finds the project from the directory the agent starts it in.
- The server sends usage `instructions` in its `initialize` reply; clients such as OMP put them in the agent's system prompt, so the agent already knows to call `atlas_status` first.

## How it works

```text
agent ──stdio──▶ atlas mcp ──files──▶ .logs/*.log, .logs/.tui-status.json, atlas.yaml     (always works)
                      └──unix socket──▶ .logs/atlas.sock ──▶ running `atlas dev`          (control tools)
```

| Capability | Source | Needs `atlas dev` running? |
|---|---|---|
| status | `.logs/.tui-status.json` (heartbeat refreshed about every second) | no, reports `running: false` |
| logs, log search | `.logs/<service>.log` (and `<service>.prev.log`) | no, shows the last run |
| config | `atlas.yaml` + `atlas.local.yaml` | no |
| `atlas_up` | starts the background runner (`atlas dev --detach`) when nothing runs, else the control socket | no: it is how you start it |
| reload, restart / stop / start service, run action | control socket `.logs/atlas.sock` | **yes** |
| wait for ready | polls the status file | needs a live heartbeat |

The control socket is served by the TUI, the background runner (`atlas dev --detach`) and `atlas dev --headless` (not `--ci`); see [Runtime › Runner and attach](runtime.md#runner-and-attach). It is a Unix domain socket with mode `0600` (only your user can use it), created while holding the project's singleton lock and removed on exit. Requests go through the same code paths as the keyboard, so `confirm`, `pause_services` and "already running" guards behave identically.

If `atlas dev` is not running, control tools return an error result: `atlas dev is not running; start it with atlas_up`. [`atlas_up`](#atlas_up) starts the stack in the background and returns once it is up; the developer's later `atlas dev` attaches to that runner (no second instance, no fight over `.logs/.tui.lock`) and `atlas dev stop` stops it. No tool stops the whole stack: that stays with the developer. Agents never run `atlas dev` in a shell (the agent hooks refuse it); `atlas_up` is the sanctioned way.

## Agent permissions and audit

By default an agent may use every control tool, exactly as before. A project whose rules say "only the developer starts and restarts the stack" says so in `atlas.yaml`:

```yaml
agents:
  control: deny      # the read-only switch: agents can read status, logs and config, nothing else
```

`atlas dev` itself enforces it (the control socket server), so any MCP client is covered, not only one front end. A refused call is a normal tool error with guidance, and nothing happens:

```text
this project's atlas.yaml denies agents restart_service on api: ask the developer to run it, or to allow it under `agents:` in atlas.yaml
```

Finer control, per tool and per target (see [Configuration › agents](configuration.md#agents)):

```yaml
agents:
  control: deny                          # default for every control tool without its own entry
  restart_service: { allow: [worker] }   # these services only
  start_service: allow
  run_action: { deny: [Reset local DB] } # everything except these actions (key or label)
  up: allow                              # atlas_up: start the stack (allow | deny, no list)
  reload: deny                           # atlas_reload: re-read atlas.yaml (allow | deny, no list)
  chat: deny                             # atlas_chat_send/tell/queue/stop (allow | deny, no list)
  share: { allow: [web] }                # atlas_share: a public URL (denied unless allowed here)
```

`up` and `reload` act on the whole stack, so they take a bare `allow` or `deny`. Both are allowed unless `control: deny` or their own entry says otherwise: an agent that can restart a service can also start and reload the stack. A denied `atlas_up` with nothing running starts nothing; the refusal is still written to the audit trail.

`atlas_status`, `atlas_logs`, `atlas_logs_search`, `atlas_config` and `atlas_wait_ready` only read and are never restricted. The policy applies to agents only: the TUI, Atlas Desktop and the CLI are you, and are never refused. It is read from `atlas.yaml` when `atlas dev` starts and `atlas.local.yaml` cannot loosen it, so a change applies on the next `atlas dev`.

### Audit trail

Every control call is recorded in `.logs/atlas-audit.log`, one JSON object per line, whoever made it:

```json
{"ts":"2026-11-13T10:00:05.123-03:00","caller":"agent","client":"omp/14.1","session":{"OMP_SESSION_ID":"s-42"},"tool":"restart_service","target":"api","args":{},"result":"denied","detail":"this project's atlas.yaml denies agents restart_service on api: ask the developer to run it, …"}
```

| Field | Meaning |
|---|---|
| `caller` | `agent` (came through `atlas mcp`) or `human` (the TUI keyboard, palette and menus, Atlas Desktop, the CLI) |
| `client` | the MCP client's `name/version` from its `initialize` handshake; absent for `human` |
| `session` | the agent host's session variables found in the environment (`OMP_SESSION_ID`, `CLAUDE_SESSION_ID`, `CLAUDE_CODE_SESSION_ID`, `CODEX_SESSION_ID`, `ATLAS_AGENT_SESSION`); absent when none is set |
| `tool` / `target` | the control command (`restart_service`, `stop_service`, `start_service`, `run_action`, `up` with target `stack`, `reload` with target `atlas.yaml`) and its service name or action key/label as written; `args` carries the other arguments (`confirmed`), cut to 200 characters each |
| `result` | `allowed` (atlas accepted it), `denied` (the `agents:` policy refused it) or `error` (let through, but atlas refused it: unknown service, confirm gate, action already running; `detail` says why) |

Read it with `atlas_logs {"service": "audit"}` (newest `lines`, oldest first) or `atlas_logs_search {"service": "audit", "query": "denied"}`; both only look at the current run unless `include_previous` is set on the search. The file is not a service: it never appears in the all-services tail, in search without `service`, or in the list of services with logs. Each `atlas dev` run starts a fresh file (the last one becomes `atlas-audit.prev.log`) and a file past 5 MB rotates the same way. Requests that never name a valid target (a missing `service` argument) are protocol errors and are not recorded.

> **Scope.** The policy limits what an agent can do *through atlas*. It does not sandbox the agent: an agent with a shell can still run `kill` or `atlas dev stop`. Use your agent host's own permission rules for that.

## Tools

All tools return text. Failures set `isError: true` with a message the agent can act on; unknown tool names and malformed requests are JSON-RPC errors.

| Tool | Arguments | Needs `atlas dev` |
|---|---|---|
| [`atlas_status`](#atlas_status) | none | no |
| [`atlas_metrics`](#atlas_metrics) | `service`, `last?` | no |
| [`atlas_logs`](#atlas_logs) | `service?`, `lines?`, `since_minutes?`, `level?` | no |
| [`atlas_logs_search`](#atlas_logs_search) | `query`, `service?`, `limit?`, `include_previous?` | no |
| [`atlas_config`](#atlas_config) | none | no |
| [`atlas_url`](#atlas_url) | `service` | no |
| [`atlas_share`](#atlas_share) | `service`, `stop?` | yes (serving the service) |
| [`atlas_config_explain`](#atlas_config_explain) | `service?` | no |
| [`atlas_up`](#atlas_up) | `wait_ready?`, `timeout_s?` | no: starts it |
| [`atlas_reload`](#atlas_reload) | none | yes (a runner) |
| [`atlas_restart_service`](#atlas_restart_service--atlas_stop_service--atlas_start_service) | `service`, `wait?`, `timeout_s?` | yes |
| [`atlas_stop_service`](#atlas_restart_service--atlas_stop_service--atlas_start_service) | `service` | yes |
| [`atlas_start_service`](#atlas_restart_service--atlas_stop_service--atlas_start_service) | `service` | yes |
| [`atlas_run_action`](#atlas_run_action) | `action`, `confirmed?` | yes |
| [`atlas_hygiene`](#atlas_hygiene) | none | no |
| [`atlas_projects_tidy`](#atlas_projects_tidy) | `apply`, `projects`, `undo` | no |
| [`atlas_wait_ready`](#atlas_wait_ready) | `service?`, `timeout_s?` | live heartbeat |
| [`atlas_work_status`](#atlas_work_status) | none | no |
| [`atlas_machine_why`](#atlas_machine_why) | none | no |
| [`atlas_heavy_status`](#atlas_heavy_status) | none | no |
| [`atlas_heavy_submit`](#atlas_heavy_submit--atlas_heavy_wait) | `action`, `confirmed?` | no |
| [`atlas_heavy_wait`](#atlas_heavy_submit--atlas_heavy_wait) | `id`, `timeout_s?` | no |
| [`atlas_last_result`](#atlas_last_result) | `name`, `project?` | no |
| [`atlas_affected`](#atlas_affected) | `files?`, `base?` | no |
| [`atlas_estimate`](#atlas_estimate) | `action` or `command`, `label?`, `inputs?`, `outputs?`, `env?`, `tools?` | no |
| [`atlas_crew_dry_run`](#atlas_crew_dry_run) | `crewmate`, `replay`, `policy?`, `triggers?`, `events?`, `origin?`, `prompt?`, `dir?` | no |
| [`atlas_chat_list`](#atlas_chat_) | `cwd?` | no (needs `atlas hostd`) |
| [`atlas_chat_read`](#atlas_chat_) | `conversation`, `last?` | no (needs `atlas hostd`) |
| [`atlas_chat_models`](#atlas_chat_) | `cwd?`, `refresh?` | no (needs `atlas hostd`) |
| [`atlas_chat_send`](#atlas_chat_) | `conversation`, `text`, `client_id?`, `now?` | no (needs `atlas hostd`) |
| [`atlas_chat_tell`](#atlas_chat_) | `conversation`, `helper`, `text`, `client_id?` | no (needs `atlas hostd`) |
| [`atlas_chat_queue`](#atlas_chat_) | `conversation`, `op?`, `client_id?`, `text?`, `place?` | no (needs `atlas hostd`) |
| [`atlas_chat_stop`](#atlas_chat_) | `conversation`, `dry_run?` | no (needs `atlas hostd`) |
| [`atlas_agents`](#atlas_agent_) | none | no (needs `atlas hostd`) |
| [`atlas_agent_start`](#atlas_agent_) | `task`, `engine?`, `role?`, `name?`, `model?`, `effort?`, `worktree?`, `client_id?` | no (needs `atlas hostd`) |
| [`atlas_agent_send`](#atlas_agent_) | `to`, `text`, `client_id?` | no (needs `atlas hostd`) |
| [`atlas_agent_ask`](#atlas_agent_) | `to`, `text`, `wait_seconds?`, `client_id?` | no (needs `atlas hostd`) |
| [`atlas_agent_reply`](#atlas_agent_) | `id`, `text` | no (needs `atlas hostd`) |
| [`atlas_agent_read`](#atlas_agent_) | `who` | no (needs `atlas hostd`) |
| [`atlas_agent_wait`](#atlas_agent_) | `who`, `any?`, `wait_seconds?` | no (needs `atlas hostd`) |
| [`atlas_agent_stop`](#atlas_agent_) | `who` | no (needs `atlas hostd`) |
| [`atlas_channels`](#atlas_channel) | none | no (needs `atlas hostd`) |
| [`atlas_channel_read`](#atlas_channel) | `id`, `since?` | no (needs `atlas hostd`) |
| [`atlas_channel_send`](#atlas_channel) | `id`, `text`, `client_id?` | no (needs `atlas hostd`) |
| [`atlas_channel_create`](#atlas_channel) | `name`, `members` | no (needs `atlas hostd`) |
| [`atlas_channel_leave`](#atlas_channel) | `id` | no (needs `atlas hostd`) |

### `atlas_status`

Is `atlas dev` running for this project, and what is each service's state? Call this first. It also lists the project's [`routes:`](configuration.md#routes) as `routes: [{name, hostname, url, port}]` (backends Atlas names but does not run, so they have no state), running or not. When it is **not** running, the answer carries `last_exit`: why the last run ended, written by the runner on its way out (`quit by user`, `stopped by a shutdown request (atlas dev stop)`, `signal SIGTERM from pid 4182`, `signal SIGHUP`, `panic: <message> at <file:line>`, `error: <message>`), or `null` when it left no word (SIGKILL, a power cut, never ran).

```json
{
  "running": true,
  "pid": 4242,
  "heartbeat_age_s": 1,
  "services": [
    { "name": "api", "state": "running", "port": 3001, "hostname": "api.shop.localhost", "url": "http://api.shop.localhost:7980",
      "health": "http://localhost:3001/health",
      "exit_code": null, "restarts": 0, "uptime_s": 412, "started_at": 1760000000, "note": null, "off": false,
      "port_conflict": null, "ready": true, "probe_error": null, "unhealthy_since": null, "unhealthy_misses": null, "unhealthy_lines": [] },
    { "name": "worker", "state": "failed", "port": 3003, "health": null,
      "exit_code": 1, "restarts": 5, "uptime_s": null, "started_at": 1760000412, "note": "gave up after 5 restarts", "port_conflict": null },
    { "name": "web", "state": "failed",  "port": 3002, "health": null,
      "exit_code": null, "restarts": 0, "uptime_s": null, "started_at": 1760000413,
      "note": "port 3002 held by PID 12345 (node, cwd /work/app): stop it yourself (kill 12345) or change the service port",
      "port_conflict": { "pid": 12345, "cmd": "node", "cwd": "/work/app" } }
  ],
  "tunnel": { "state": "running", "local_port": 54320, "ssh_host": "prod-db" }
}
```

Per service: `exit_code` is the last exit status of the process (`null` while it runs, never exited, or died on a signal); `restarts` the restart attempts in the current streak; `uptime_s` seconds `running` (`null` otherwise); `started_at` unix seconds of the last spawn; `note` the sidebar annotation (`waiting for :3001 (12s)`, `waiting for ready_log (12s)`, `start timeout: still waiting for :3001 (75s)`, `restarting in 4s (2/5)`, `dependency db failed`, …).

`port_conflict` is `{pid, cmd, cwd}` of the **foreign** process that held the service's port at its last start (a dev server started outside atlas), `null` otherwise; `cwd` is `null` where the OS will not say (Windows). When another service of this project listens on the port, the object also has `service` with its name. It is its own field, never folded into `note`, and it clears when the holder exits. It is not yours to kill: report it to the user, who can stop it themselves or change the service port (there is deliberately no tool for ending it).

Health fields (see [Health and readiness](configuration.md#health-and-readiness)), present on every row:

| Field | Meaning |
|---|---|
| `ready` | result of the service's optional `ready:` probe: `true` while `running`, `false` while `degraded` by a failing probe, `null` when it has none (or it is not up) |
| `probe_error` | why a `degraded` service is degraded: the failing probe's message (`GET /ready → 503`, `connection refused`, `timed out after 5s`, `` `cmd` exited 1: … ``) or the repeating log line (`repeating error: …`); `null` otherwise |
| `unhealthy_since` | unix seconds an `unhealthy` (hung) service stopped answering; `null` otherwise |
| `unhealthy_misses` | liveness probes missed in a row at that moment; `null` otherwise |
| `unhealthy_lines` | the service's last output lines (up to 20) at that moment, so you can see what it was doing when it hung; `[]` otherwise |
| `memory_rss` | bytes of the service's whole process tree, rounded to whole MB; `null` while it is not running |
| `memory_trend` / `memory_trend_mb_min` | `rising`, `flat` or `falling` and its signed MB per minute; `null` until ~30 s of samples exist |
| `budget_state` | `ok`, `warn` (over `memory_warn`: the service is `degraded` and `probe_error` says `using 2.1 GB, over memory_warn 1.5 GB`) or `over` (over `max_memory`); see [Memory](configuration.md#memory) |
| `memory_leak` | `leak suspected: +600 MB over 12 reloads` while RSS only grows from one reload or restart to the next; `null` otherwise. The whole series is [`atlas_metrics`](#atlas_metrics) |

A hung service looks like this (`note` is `unhealthy for 42s: 3 missed probes`):

```json
{ "name": "web", "state": "unhealthy", "port": 3002, "health": "http://localhost:3002/",
  "exit_code": null, "restarts": 0, "uptime_s": 900, "note": "unhealthy for 42s: 3 missed probes",
  "ready": null, "probe_error": null, "unhealthy_since": 1760000870, "unhealthy_misses": 3,
  "unhealthy_lines": ["12:01:04 [stderr] Error: ETIMEDOUT db.internal:5432", "…"] }
```

`shares` lists the open [public shares](#atlas_share) as `{service, url, provider, pid}` (empty when none). `tunnel` is `null` when no [SSH tunnel](configuration.md#tunnel) is running; otherwise its `state` uses the same values as services (`failed` while reconnecting). Tunnel ssh output is readable with `atlas_logs` (`service: "tunnel"`).

`state` is one of `starting`, `running`, `degraded`, `unhealthy`, `failed`, `stopped`, `disabled` (stopped by a user/agent, or left out of the run), `suspended` (paused by an action). `unhealthy` = the process is alive but stopped answering its health probe (hung; nothing exited, so not `failed`). `degraded` = it answers, but its `ready:` probe fails, the same error keeps repeating in its log, or it is over its `memory_warn` budget; `probe_error` says which. `off: true` marks a service left out of this run by `atlas dev SERVICE…` / `--profile` (state `disabled`): start it with `atlas_start_service`, which clears the flag. When nothing is running: `{"running": false, "reason": "no status file", "hint": "atlas dev is not running; start it with atlas_up"}`. Other reasons: the pid is dead, or the heartbeat is older than 120 s.

### `atlas_url`

Where one service answers: `{service, hostname, url, port, state}`. `url` is the service's [name](configuration.md#hostnames) through the [local proxy](cli.md#atlas-dev-proxy) while `atlas dev` serves it (`http://api.shop.localhost:7980`), else `http://localhost:<port>`, and `null` for a service without a port. `state` is the service's state in the live run, `null` when `atlas dev` is not running (the URL is then what the config would serve). An unknown name is an error that lists the real ones. Use it instead of guessing `localhost:<port>`; `atlas_status` rows and `atlas_config` services carry the same `hostname` and `url`.

### `atlas_share`

A public `https://….trycloudflare.com` URL to one running service ([#882](https://github.com/codeatlasdev/atlas/issues/882)), for a webhook, a phone off the network or a reviewer: what [`atlas dev share <service> --detach --json`](cli.md#atlas-dev-share) prints, `{service, url, provider, pid}`. A service already shared returns its open share. `stop: true` closes it (`{service, stopped: true}`). **Denied to agents unless `atlas.yaml` allows it** with `agents: { share: allow }` or `{ share: { allow: [web] } }`, whatever `control:` says: the URL puts the service on the internet. Closing a share is always allowed. Both are recorded in the [audit trail](#audit-trail). Needs `cloudflared` installed and `atlas dev` serving the service through the local proxy.

### `atlas_config_explain`

The config a run would use, before starting anything ([#878](https://github.com/codeatlasdev/atlas/issues/878)): per service `{hostname, url, port, command, dir, depends_on, health, ready_log, enabled, autostart, env}`, each value as `{value, source, line}` (`line`: 1-based line in `atlas.yaml` or `atlas.local.yaml`, null otherwise). `source` is `atlas.yaml`, `atlas.local.yaml`, `auto` (a leased [`port: auto`](configuration.md#automatic-ports)), `env_files`, `atlas` (what Atlas injects: `PORT`, `ATLAS_URL_<SERVICE>`) or `default`. `command` is `{written, runs, source}`: `runs` is the command after `${service.field}` references and the framework port flags, what the process will be. Env values that look secret are `[redacted]`. `service` limits it to one service; an unknown name is an error that lists the real ones. Same JSON as `atlas config explain --json`.

### `atlas_metrics`

Memory of one service over time ([#131](https://github.com/codeatlasdev/atlas/issues/131)): the series `atlas dev` keeps, so an agent can measure before and after a change (a refactor, a dependency bump, a suspected leak) without ad-hoc `ps` sampling. Works from `.logs/.tui-metrics.json`, so it needs no live control socket, but only a running `atlas dev` writes it.

| Argument | Type | Default | Notes |
|---|---|---|---|
| `service` | string | required | Name exactly as in `atlas.yaml` (see `atlas_config`); an unknown one lists the known services. |
| `last` | integer ≥ 1 | the whole series | Only the newest N samples. |

```json
{
  "service": "web", "running": true, "state": "degraded", "updated_at": 1760000900, "interval_s": 5,
  "samples": [[1760000890, 1363148800], [1760000895, 1420296192], [1760000900, 1426063360]],
  "rss_bytes": 1426063360, "min_bytes": 1363148800, "max_bytes": 1426063360,
  "trend": "rising", "trend_mb_per_min": 360.0, "budget_state": "warn", "cycles": 11,
  "leak": "leak suspected: +660 MB over 11 reloads"
}
```

`samples` are `[unix_seconds, bytes]` pairs, oldest first, one every `interval_s` (5 s), up to the last hour (720). Bytes are the whole process tree (on macOS the physical footprint). `trend` is `rising`, `flat` or `falling` (`null` until ~30 s of data), `trend_mb_per_min` its signed speed, `budget_state` `ok` / `warn` / `over` against the service's [`memory_warn` / `max_memory`](configuration.md#memory), `cycles` the reloads and restarts the leak watch has counted, and `leak` the suspicion (`null` when none). `running` is `false` when no live `atlas dev` owns the project: the series is then what the last run left, and `state` is `null`. Before anything was sampled the tool errors with `no metrics yet: …`.

### `atlas_logs`

Tail logs from `.logs/`. ANSI is already stripped. Each returned line is `[service:line_no] HH:MM:SS [stdout|stderr] text`.

| Argument | Type | Default | Notes |
|---|---|---|---|
| `service` | string | all merged by timestamp | Must have a log file; otherwise the error lists services that do. Project [action](runtime.md#actions) output: `action:<label>` (e.g. `action:Run checks`) or the file name `action-run-checks`. The requests the [local proxy](cli.md#atlas-dev-proxy) forwarded to a service: `proxy:<service>` (one line each, `HH:MM:SS [proxy] GET /orders 500 12ms`, path without its query string); a merged read shows them between the service's own lines. `audit`: the [audit trail](#agent-permissions-and-audit) of control calls (`HH:MM:SS agent omp/14.1 restart_service api -> denied: …`); it is never merged into the all-services tail, and `level` / `since_minutes` do not apply to it. |
| `lines` | integer 1 to 2000 | 100 | Trailing lines to return. |
| `since_minutes` | integer ≥ 0 | none | Only lines from the last N minutes (by the `HH:MM:SS` prefix, local time, capped at 24 h). Lines without a timestamp (stack-trace continuations) are kept. |
| `level` | `error` \| `warn` | none | `error` = errors only; `warn` = warnings and errors. Detected from text (`error`, `fatal`, `panic`, `warn`, color codes). |

Individual lines longer than 2,000 characters are clipped with `… [clipped]`. Empty result: `(no matching log lines)`. A log file larger than 8 MiB is read from its end only (the line numbers in `[service:line_no]` stay the true line numbers of the file); the disk log itself rotates to `<service>.prev.log` at 50 MiB. Lines on disk are the assembled lines (partial lines joined, progress-bar `\r` updates collapsed, lines over 16 KiB cut with ` … [truncated]`).

```text
[api:212] 10:00:05 [stderr] ERROR db down
[web:88] 10:00:07 [stdout] warn: slow
```

### `atlas_logs_search`

Search logs. `query` is a literal substring, or a regex when wrapped in slashes (`/ECONNREFUSED|timeout/`). Matching is case-insensitive. Files are streamed line by line (CRLF and invalid UTF-8 are handled) and only the newest `limit` hits are kept, so searching a large log does not load it into memory.

| Argument | Type | Default | Notes |
|---|---|---|---|
| `query` | string | **required** | Non-empty. Invalid regex is an error. |
| `service` | string | all | Restrict to one service. Errors with the list of known services if it has neither a current nor a previous log. |
| `limit` | integer 1 to 500 | 50 | The **most recent** `limit` matches are returned. |
| `include_previous` | boolean | `false` | Also search the previous run's logs (`<service>.prev.log`); those lines are tagged `(prev run)`. |

Empty result: `(no matches)`.

### `atlas_config`

Summary of `atlas.yaml` merged with `atlas.local.yaml`, so the agent learns valid service names and action keys/labels. Without an `atlas.yaml` it summarizes the [detected](configuration.md#no-atlasyaml-detected-config) stack and says so in `source` (`"file"` or `"detected"`). Fails with the validation message if an `atlas.yaml` exists but is invalid.

```json
{
  "project": "shop",
  "source": "file",
  "services": [
    { "name": "api", "port": 3001,
      "depends_on": [{ "service": "database", "condition": "healthy" }],
      "command": "bun run dev:api", "enabled": true }
  ],
  "actions": [
    { "key": "R", "label": "Reset local DB", "confirm": "This wipes the local database. Continue?",
      "pause_services": ["api"], "session": false }
  ]
}
```

### `atlas_up`

Start this project's stack in the background and return its status once the runner is up and has written its first heartbeat. It is `atlas dev --detach` (what Atlas Desktop and hostd run), so the services outlive your session and the developer's `atlas dev` attaches to them.

- **Idempotent.** When a runner (yours, the developer's `--detach`, hostd's) or an `atlas dev` TUI already runs, nothing starts and the current status comes back with `started: false`. Two agents calling at once get one runner.
- Returns the same JSON as [`atlas_status`](#atlas_status) plus `started` (this call started it) and, while services are still starting, a `hint` pointing at `atlas_wait_ready`. `wait_ready: true` also blocks until every service is running and healthy (`timeout_s`, 1-600, default 60) and adds `ready`; on timeout the error says the stack is up but not ready, with the same reasons as `atlas_wait_ready`.
- An invalid `atlas.yaml` is the tool error (the text `atlas config check` prints); nothing starts.
- Gated by the [`agents:` policy](#agent-permissions-and-audit) key `up` and audited as `up` / `stack`.
- The runner writes its output to `.logs/runner.log`. To stop it the developer runs `atlas dev stop`; there is no MCP tool for that.

### `atlas_reload`

Re-read `atlas.yaml` and `atlas.local.yaml` in the running runner and apply what changed, without a restart of the stack. The file is validated like `atlas config check` first; when it does not pass (unreadable, unknown key, bad dependency) **nothing changes** and the error comes back (`not reloaded, the running config is unchanged: …`). When it passes:

```json
{ "reloaded": true, "added": ["worker"], "removed": ["old"], "restarted": ["api"], "unchanged": ["web"], "needs_restart": [] }
```

- **restarted**: services whose block differs (command, port, env, probes, …) are stopped and started from the new definition. A service that was stopped by hand stays stopped, with the new definition.
- **added** start after their dependencies like at boot; **removed** are stopped and forgotten. **unchanged** keep their process (same pid).
- Actions, `env_files` and `mobile` follow the new file. `needs_restart` names what only a new `atlas dev` applies: `agents` (the policy is read when the run starts, so an agent that edits the file cannot loosen it), `infra` and `tunnel`.
- Services added with `atlas -- <cmd>` are not in the file and are left alone.
- Only a runner reloads (the one `atlas_up` starts). An `atlas dev` that owns a terminal answers with the key to quit and restart; a terminal attached to the runner keeps its old service list until it attaches again.
- Gated by the policy key `reload`, audited as `reload` / `atlas.yaml`. Follow with [`atlas_wait_ready`](#atlas_wait_ready).

### `atlas_restart_service` / `atlas_stop_service` / `atlas_start_service`

Argument: `service` (name exactly as in `atlas.yaml`; unknown names return an error listing the known ones).

- **restart**: stop, then start. Also works to start a service that is stopped or failed.
- **stop**: stop the service and mark it `disabled`: health checks skip it and it is never auto-restarted.
- **start**: bring a stopped, disabled or failed service back (same mechanism as restart).

All three return as soon as the request is accepted, not when the service is up:

```json
{ "service": "api", "queued": true, "next": "restart is queued: atlas_wait_ready {\"service\": \"api\"} waits for it (or pass wait: true)" }
```

`atlas_restart_service` also takes `wait: true` (and `timeout_s`, default 60): it then returns after the service is running and healthy again, with `ready` carrying the `atlas_wait_ready` answer, and fails with its last errors when it does not come back. Without it, follow with [`atlas_wait_ready`](#atlas_wait_ready). When the project's [`agents:` policy](#agent-permissions-and-audit) denies the call, the result is an error telling the agent to ask the developer.

### `atlas_run_action`

Run an `atlas.yaml` action by `action` (its key character or its label, case-insensitive; key wins) in the running `atlas dev`.

| Argument | Type | Default | Notes |
|---|---|---|---|
| `action` | string | **required** | Key or label, see `atlas_config`. |
| `confirmed` | boolean | `false` | Set `true` **only after the user approved** the action's confirm text. |

**Confirm gate.** An action with a `confirm:` message is destructive by declaration. Without `confirmed: true` the call is refused and the text is returned:

```text
action 'Reset local DB' requires confirmation: "This wipes the local database. Continue?". Ask the user, then retry with confirmed: true.
```

The agent must show that text to the user and retry only if they agree. Other errors: unknown action (lists known ones), the action is already running, or (runner / headless) the action has a `platform` (needs the TUI device picker) or is a `session: true` action (needs the terminal that owns it), both owner-TUI only. On success: `{ "action": "Reset local DB", "queued": true }`. The command runs in the background (paused services are restarted when it ends); watch progress with `atlas_status` and `atlas_logs`. A `session: true` action opens its tab in the owner TUI.

### `atlas_hygiene`

Look-only report of what Atlas and agents left behind: orphaned tagged processes (`orphans[]`: `pid`, `name`, `session`, `kind`, `label`, `project`), disk per project (`projects[]`: `target`, `node_modules`, `logs`, `worktrees`, `indexed`), registered temp/cache dirs against their caps (`dirs[]`) and what a fix would free (`freeable`). It is the same value as `atlas doctor --hygiene --json`. It changes nothing: to free anything, tell the user to run `atlas doctor --hygiene --fix` (or use Settings > Workspaces > Hygiene in Atlas Desktop). See [sessions and hygiene](runtime.md#sessions-and-hygiene).

### `atlas_projects_tidy`

Keeps Atlas's list of projects and worktrees true to git and the disk: the same as [`atlas work tidy --json`](cli.md#atlas-work-new-to-clean). It edits only Atlas's records (no folder, branch or git worktree is deleted) and is a dry run unless asked to apply.

| Argument | Type | Default | Notes |
|---|---|---|---|
| `apply` | boolean | false | Write the changes. |
| `projects` | boolean | false | Also drop projects whose folder is gone for sure. |
| `undo` | boolean | false | Take back the last applied run. |

Returns `{applied, removed, moved, added, kept, batch}`; every `kept` entry says `why` (`volume`, `denied`, `repository`, `locked`, `project`, `worktrees`).

### `atlas_wait_ready`

Block until a service (or every service) is `running`, polling the live status twice a second. `running` already includes the service's `ready:` probe when it has one, so a `degraded` or `unhealthy` service is still waited for.

| Argument | Type | Default | Notes |
|---|---|---|---|
| `service` | string | all | When omitted, `disabled` and `suspended` services are not waited for. A targeted service that is disabled keeps waiting. |
| `timeout_s` | integer 1 to **600** | 60 | Values above 600 are clamped. |

Results:

- ready: `ready after 3.2s` followed by `api=running web=running` (never reported in under 1.5 s, so a call right after a restart cannot see the old `running`);
- a service entered `failed`: error `service 'api' failed` plus all states (fails fast);
- timeout: error `timed out after 60s waiting for readiness` plus all states, then one block per blocking service that carries a reason: for `degraded` the failing probe's message (`api: ready probe failed: GET /ready → 503`, or the repeating line), for `unhealthy` how long it has been hung, how many probes it missed and its last output lines:

  ```text
  timed out after 60s waiting for readiness
  api=degraded web=unhealthy
  api: ready probe failed: GET /ready → 503
  web: unhealthy for 42s (3 missed probes); last output:
      12:01:04 [stderr] Error: ETIMEDOUT db.internal:5432
  ```

  With `service` set, only that service is listed.
- atlas not running: error `atlas dev is not running; start it with atlas_up`.

> **Client timeouts.** MCP clients cancel a call that takes too long. OMP's default is 30 s per request, so a `timeout_s` above about 25 will be cut off by the client. Either keep `timeout_s` ≤ 25 and call again, or raise the client timeout (OMP: `"timeout": 120000` in the server entry, up to cover the 600 s maximum if you need it). Atlas itself answers every control request within 30 s.

### `atlas_work_status`

Read-only; starts nothing. What is going on in the repository: every worktree and open pull request, who else changes the same files, and one next command each. It is the document of [`atlas work status --json`](cli.md#atlas-work-status). Read it before you start or remove work.

### `atlas_machine_why`

Read-only and machine-wide: every process grouped by owner, the same report as [`atlas machine why --json`](cli.md#atlas-machine). An agent uses it to tell its own load from another session's. `groups[].session` is `null` for what nothing in Atlas started; `suspected` marks an owner or project read from a command line. `pressure` is `ok`, `warn` or `critical`; `swap_used_bytes` is `null` on Windows.

```json
{ "cores": 12, "mem_available_pct": 9, "total": { "processes": 640, "cpu": 911.0, "mem": 21474836480 },
  "groups": [ { "session": "pty-3", "name": "omp", "project": "atlas", "suspected": false, "processes": 14,
                "cpu": 402.5, "mem": 6442450944,
                "runs": [ { "what": "tests", "name": "bun", "processes": 9, "cpu": 380.0, "mem": 5368709120 } ] } ] }
```

### `atlas_heavy_status`

Read-only and machine-wide (it needs no project and no `atlas dev`): the queue of heavy jobs shared by every project, worktree and agent on this machine ([`atlas work run --heavy`](cli.md#atlas-work-run---heavy)).

```json
{ "slots": 2, "load": 3.1, "mem_available_pct": 42,
  "running": [ { "label": "gate", "command": "bun run check", "cwd": "/work/atlas-wt-a", "project": "atlas-wt-a",
                 "pid": 4242, "user": "mvilacad", "state": "running", "queued_at": 1763040000000, "started_at": 1763040004000,
                 "slot": 0, "age_s": 61, "avg_s": 240, "eta_s": 179 } ],
  "queued":  [ { "label": "gate", "...": "...", "state": "queued", "age_s": 20, "avg_s": 240, "eta_s": 179 } ] }
```

`load` is the 5-minute load average and `mem_available_pct` the percent of memory free (each `null` where the OS cannot tell). `eta_s` is the seconds until a running job ends, or until a queued job starts, computed from the rolling average of the last 8 successful runs of the same `label`; `null` when the label has no history. **Agents should run heavy commands (cargo build/test, `bun run check`, e2e suites, benches) as `atlas work run --heavy -- <cmd…>` instead of spawning them directly**, so a dozen agents never overload the machine; use this tool to see who holds the slots and how long the wait is.

### `atlas_heavy_submit` / `atlas_heavy_wait`

`atlas_heavy_submit` queues an `atlas.yaml` action as a heavy job and returns `{id, label, log, wait}` at once; no `atlas dev` is needed. It takes the same rules as `atlas_run_action`: an action with `confirm:` is refused until `confirmed=true`, and the project's `agents:` policy for `run_action` applies. It takes declared actions only, because a free command sent over MCP would not pass the agent guards; queue any other command from the shell with `atlas work run --heavy --detach --json -- <cmd>`.

`atlas_heavy_wait` answers for either kind of job: `{id, label, state, exit_code, position, eta_s, log}`, with `state` one of `queued`, `running`, `done`, `cancelled`, `lost`. It returns when the job ends, or after `timeout_s` (default 60, at most 240; see the client timeouts note above). Call it again to keep waiting: nothing is started twice.

### `atlas_last_result`

Read-only and machine-wide (no project, no `atlas dev`): the last outcome of a task, action or command that went through the [task cache](cli.md#task-cache-atlas-work-run---cache-atlas-machine-cache), whoever ran it. `name` is the action label, the `--label` or the exact command line; `project` narrows it to one project (the folder name of its root). An unknown name is an error.

```json
{ "name": "test", "command": "cargo test", "project": "atlas", "key": "9f2c…64 hex…",
  "hit": true, "exit": 0, "duration_ms": 184000, "at": 1763040000000,
  "log_tail": "test result: ok. 412 passed…", "saved_ms": 184000 }
```

`hit: true` means the result came from the cache and nothing ran (`duration_ms` is how long the command took when it really ran, `saved_ms` the time the hit saved); `hit: false` means it ran. `log_tail` is the last ~2 KiB of both streams. Failures are reported too (`exit` ≠ 0) though only exit 0 is cached. Check it before rerunning a build or a suite, and run it as `atlas work run --cache -- <cmd>` so another agent's identical run answers in milliseconds.

### `atlas_affected`

Read-only and it starts nothing: what a change affects, so an agent runs the few things the change can break instead of the whole suite. `files` are the changed files (relative to the project root, absolute paths inside it work too); omit them and the tool uses this worktree's change: committed since the merge base with `base` (default `origin/main`, else `main`, else `master`), plus staged, unstaged and untracked files (files git ignores are not changes). Outside a git repository `files` is required.

```json
{ "source": "rules", "base": null, "files_from": "git",
  "files": ["crates/atlas-core/src/lib.rs"],
  "tasks": ["Run checks"], "tests": ["cargo test -p atlas-core"],
  "routes": ["/docs"], "builds": ["site"] }
```

`source` says which graph answered, in this order:

1. `command`: the plugin the project declares as [`affected: { command }`](configuration.md#affected) in `atlas.yaml`. It runs in the project root, receives the changed files on stdin (one per line) and prints `{tasks, tests, routes, builds}` JSON (every key optional). A project that already has a test graph or a route-impact script plugs it in here (`bun scripts/affected.ts --json`). A failing plugin is an error carrying its stderr, never a silent fallback to another graph.
2. `rules`: the graph declared inline as [`affected: { rules }`](configuration.md#affected): globs to tasks, tests, routes and builds.
3. `checks`: the project's [`affected.checks`](configuration.md#checks), when there is no `command` or `rules`: the reached checks, ids in `tasks` and commands in `tests`.
4. `cache_inputs` (fallback, none of the above): the `atlas.yaml` actions with a `cache:` block whose `inputs` globs match a changed file, in `tasks` by label. `tests`, `routes` and `builds` are empty because nothing declares them.

Empty lists mean nothing declared is affected. This repository uses the plugin form: `affected: { command: bun scripts/check-changed.ts --json --stdin }` returns the check commands in `tests` and the changed crates plus their dependents in `builds`.

### `atlas_estimate`

Read-only and it runs nothing: what running a task would cost right now. Pass `action` (an `atlas.yaml` action by label, case-insensitive, or by key) or `command` with optional `label`, `inputs`, `outputs`, `env` and `tools`, the same as the [`atlas work run --cache`](cli.md#task-cache-atlas-work-run---cache-atlas-machine-cache) flags so the key matches.

```json
{ "name": "Run checks", "command": "cargo test", "project": "atlas",
  "runs": 5, "median_ms": 184000, "p90_ms": 231000, "sources": ["task cache"],
  "would_hit": true, "saved_ms": 184000, "key": "9f2c…64 hex…", "key_error": null,
  "run_with": "atlas work run --cache --label 'Run checks' --input 'crates/**' -- 'cargo test'", "note": null,
  "queue": { "slots": 3, "running": 1, "queued": 0, "load": 2.4, "mem_available_pct": 61, "wait_eta_s": 0, "label": "Run checks" } }
```

- **Duration.** `median_ms` and `p90_ms` (nearest rank) of the runs that really happened: the task cache's recorded misses of that label or command line (the last 64 runs the cache saw), else the [heavy queue's](cli.md#atlas-work-run---heavy) history of the same label (last 8 runs, whole seconds; not pooled with the cache's, because a cached `--heavy` action is written to both for the same run). Cache hits are not samples (they replay the original duration). With no history `runs` is `0` and the durations are `null`: no number is invented.
- **`would_hit`.** The cache key is computed from the bytes on disk now (uncommitted edits included) and looked up without marking the entry as used: `true` means an identical run is stored, so `run_with` returns it in milliseconds from any worktree and `saved_ms` is what that saves. Editing an input flips it to `false`. `key_error` says why a key could not be computed (a bad glob, a tool without `--version`).
- **`queue`.** The machine-wide heavy queue: slots, jobs running and waiting, 5-minute load, percent of memory free, and `wait_eta_s`, the seconds until a slot frees for a new job (`0` with a slot free, `null` when the history cannot tell). With many jobs ahead, run the cheap checks first.
- An action without a `cache:` block has durations but no key and `run_with: null`; `note` says how to make it cacheable.

An unknown action, both `action` and `command`, or an invalid glob in `inputs` is an `isError` result naming the problem.

### `atlas_crew_dry_run`

Read-only: it starts no agent, spends no token and touches no repository. It rehearses a policy or trigger change of an [Atlas Crew](crew.md#dry-run-replay-and-the-scenario-suite) crewmate against a recorded task and returns what the crew server would decide, the same report as `atlas crew dry-run --json`. This is the owner's tool: a crewmate's own tools come from hostd's server and never list it.

`crewmate` is the crewmate's id and `replay` a recording of a real turn (`task:<id>`, listed by `atlas crew replays <crewmate>`) or the path of a replay file. `policy` is a list of `crew_policy_set` arguments and `triggers` the crewmate's triggers as a whole; both are applied to a copy. `events` is a timeline (`{at, kind?, trigger?, text?, key?, repo?}`); without it one task starts now as `origin` says (`owner`, `automatic`, `stranger`, `delegated`).

```json
{ "report": 1, "crewmate": "c1", "engine": "claude", "spent": { "tokens": 0, "usd": 0 },
  "steps": [ { "n": 2, "kind": "call", "tool": "Bash", "input": "git push origin HEAD", "class": "external", "action": "git_push",
               "decision": { "decision": "deny", "source": "policy", "rule": "org.no-push", "scope": "crew" },
               "before": { "decision": "allow", "source": "mode" }, "changed": true } ],
  "summary": { "events": {}, "calls": { "allow": 1, "deny": 1 }, "changed": 1, "after_stop": 0 } }
```

An unknown crewmate, a recording that does not exist, a replay of a newer format than this atlas reads, or a change that does not validate is an `isError` result naming the problem.

### `atlas_chat_*`

The [project chats](cli.md#atlas-chat), for an agent: `atlas_chat_list`, `atlas_chat_read` (the newest `last` events, default 100) and `atlas_chat_models` only read; `atlas_chat_send`, `atlas_chat_tell`, `atlas_chat_queue` with an `op` and `atlas_chat_stop` act, under the `agents: { chat: allow | deny }` policy, and are written to the audit trail (never the message's text). Each returns the JSON of the same `atlas chat --json` command; a failure is its `{"error": {"code", "message", "args", "next"}}`.

There is no tool that answers a permission request, trusts a folder or changes a permission mode: those are the person's. `send` starts a turn on the person's own account.

### `atlas_agent_*`

[Messages between agents](agents.md#agents-that-talk-to-each-other): `atlas_agents` lists them, `atlas_agent_send`, `atlas_agent_ask` (waits 120 s unless `wait_seconds` says otherwise) and `atlas_agent_reply` write, `atlas_agent_read` reads what one said last. Each returns the JSON of the same `atlas agent --json` command; a refusal is `{"ok": false, "code", "reason", "message", "next"}`. What a tool sends is always an agent's, and no tool turns the talk back on once it was stopped.

`atlas_agent_wait` (`who`, `any?`, `wait_seconds?` up to 240) waits for several, and `atlas_agent_stop` stops a helper you started.

### `atlas_channel*`

[Agents in channels](agents.md#agents-in-channels): `atlas_channels` lists the ones you are in, `atlas_channel_read` reads one, `atlas_channel_send` posts as you and wakes whom you name with `@`, `atlas_channel_create` makes one and `atlas_channel_leave` leaves it. Each returns the JSON of the same `atlas channel --json` command.

### Typical agent workflow

0. Not running? `atlas_up {"wait_ready": true}` starts it in the background. Edited `atlas.yaml`? `atlas_reload`, then `atlas_wait_ready`.
1. `atlas_status`: is it up, what is failing?
2. `atlas_logs {"level": "error"}` or `atlas_logs {"service": "api", "lines": 200}`; `atlas_logs_search {"query": "/ECONN|timeout/"}`.
3. Fix the code.
4. `atlas_restart_service {"service": "api", "wait": true}` (or then `atlas_wait_ready {"service": "api"}`). A `degraded` or `unhealthy` service shows up in step 1 with its reason (`probe_error`, `unhealthy_lines`): read those before the logs.
5. Re-check logs.

Deciding what to run after an edit, without starting anything:

1. `atlas_affected {}`: which tasks, tests, routes and builds the change touches (add `files` to ask about an edit you have not made yet).
2. `atlas_estimate {"action": "<task>"}` for each: `would_hit` (it costs nothing), `median_ms`/`p90_ms`, and the `queue` wait. Run the cheap ones first.
3. Run each as the `run_with` line it returns (`atlas work run --cache [--heavy] …`). `atlas_last_result` shows what it printed.

## Set up your client

`atlas` must be on `PATH` (see [Installation](installation.md)). With no `--dir`, `atlas mcp` serves the nearest ancestor of its working directory that contains `atlas.yaml`; clients launch servers from the project directory, so a bare `atlas mcp` is usually all you need. Pass `--dir <path>` (or set the client's `cwd`) to pin a project.

### OMP (primary)

`atlas setup omp --apply` does this for you: it writes the plugin `~/.atlas/omp-plugin/` (its `.mcp.json` registers the server) and runs `omp plugin link`. Manual alternative, project-level, committed with the repo, `.omp/mcp.json`:

```json
{
  "mcpServers": {
    "atlas": {
      "type": "stdio",
      "command": "atlas",
      "args": ["mcp"],
      "timeout": 120000
    }
  }
}
```

User-level (all projects), `~/.omp/agent/mcp.json`: same shape. Add `"cwd": "/path/to/project"` there if you want one fixed project, otherwise OMP's working directory is used and Atlas finds the project from it.

Notes for OMP:

- `timeout` is in milliseconds. OMP's default request timeout is 30 s (also `OMP_MCP_TIMEOUT_MS`); `120000` leaves room for `atlas_wait_ready` calls with a larger `timeout_s` (see [Client timeouts](#atlas_wait_ready)).
- OMP puts the server's `instructions` into the system prompt. To disable that for this server, set `"instructions": false` in the entry.
- OMP may send string JSON-RPC ids; Atlas echoes ids back unchanged, so that works.
- Discovery waits briefly and then continues in the background; the tools may appear a moment after startup.
- Commands: `/mcp list` (servers and tools), `/mcp test atlas` (connect and list), `/mcp reload` (re-read config), `/mcp reconnect` (restart the server process, e.g. after `atlas update`).
- OMP also imports MCP configs from Claude Code, Codex and Cursor, so any of the setups below is picked up by OMP as well.

`atlas setup claude-code --apply` / `atlas setup codex --apply` write these entries for you ([Agent setup](agents.md)); the manual forms:

### Claude Code

```bash
claude mcp add --scope user atlas -- atlas mcp
```

or `--scope project` / a `.mcp.json` at the project root (user scope lives in `~/.claude.json`):

```json
{ "mcpServers": { "atlas": { "command": "atlas", "args": ["mcp"] } } }
```

### Codex

`~/.codex/config.toml`:

```toml
[mcp_servers.atlas]
command = "atlas"
args = ["mcp"]
```

### Cursor

`.cursor/mcp.json` in the project:

```json
{ "mcpServers": { "atlas": { "command": "atlas", "args": ["mcp"] } } }
```

### Any other client

Run `atlas mcp [--dir <project>]` as a stdio server. Quick manual check:

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"atlas_status"}}' \
  | atlas mcp
```

## Protocol notes

- `initialize` returns the requested protocol version if Atlas supports it, otherwise `2025-11-25`; `serverInfo` is `{ "name": "atlas", "version": <atlas version> }`; capabilities: `tools` with `listChanged: false`.
- `ping`, `tools/list` and `tools/call` are served even if the client skipped the handshake. Notifications never get a reply.
- Requests run concurrently, so a long `atlas_wait_ready` never blocks `ping` or other calls.
- JSON-RPC batches are accepted only when the negotiated version is `2025-03-26` (the only revision that has them); otherwise they get error `-32600`. Request ids must be strings or numbers.
- stdout is protocol only. Diagnostics go to stderr; `atlas mcp` prints `atlas mcp: serving <dir> on stdio` there.
- The server exits when the client closes stdin, after answering in-flight calls.

## Troubleshooting

| Symptom | Cause / fix |
|---|---|
| Tools missing in the client | `atlas` not on the client's `PATH` (GUI apps often lack your shell `PATH`: use the absolute path, e.g. `~/.atlas/bin/atlas`). In OMP run `/mcp test atlas`. |
| `atlas_config` fails | `atlas.yaml` not found from the working directory (set `--dir` or `cwd`) or invalid (`atlas config check`). |
| `atlas_status` says `running: false` but the TUI is open | The agent is looking at a different project directory than the TUI. Compare the `--dir`/`cwd`. |
| `atlas dev is not running; start it with atlas_up` | Call `atlas_up` (agents), or start `atlas dev` (or `atlas dev --detach` / `--headless`) for that project. `--ci` does not serve control. |
| Control call: `timed out waiting for atlas dev` | The run loop did not answer within 30 s (it is stuck or shutting down). |
| `atlas_wait_ready` times out with `degraded` / `unhealthy` | The service is up but not usable (`degraded`: its `ready:` probe fails or an error keeps repeating) or hung (`unhealthy`). The timeout message names the reason; see [Health and readiness](configuration.md#health-and-readiness). |
| `atlas_wait_ready` cut off after 30 s | Client timeout shorter than `timeout_s`; see [Client timeouts](#atlas_wait_ready). |
| `unknown service 'x'. Known services: …` | Use names from `atlas_config`. |
| `no log file for service 'x'` | The service has not produced a log yet. Command-less services never have one. |
| Stale `.logs/atlas.sock` after a crash | Harmless: the next `atlas dev` replaces it. |
