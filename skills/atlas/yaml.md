# atlas.yaml cheat sheet

Reference for the `atlas` skill. Condensed so you can edit safely; the complete, authoritative reference is `docs/configuration.md` in the Atlas repo (field semantics, tunnel, mobile, env_files, full example). Anything not listed here: read that file or run `atlas config schema`.

**Always validate after editing:** `atlas config check` (prints `OK: <path> is valid`, or every error and exit `1`; non-fatal `warning:` lines exit `0`). Unknown keys are errors with a "did you mean". Apply it with `atlas_reload` (a background runner, which `atlas_up` starts, restarts only the services whose block changed; an invalid file changes nothing); an `atlas dev` in the user's terminal does not reload: they restart it.

## Shape

```yaml
name: shop                      # required
pre_command: ""                 # omit = auto-detect JS install; "" = never install
pre_command_when: always        # always (default with a pre_command) | lockfile; auto-detect is always lockfile-gated; output in .logs/setup.log
env_files: [.env]               # atlas.yaml only; later wins; missing files skipped
infra:
  compose_file: docker-compose.yml   # `docker compose -f <file> up -d` before apps; never `down`
services:
  database:                     # no command = externally managed (docker), only port-watched
    port: 24312                 # host port mapped in compose ("24312:5432"); block 24310-24319
    hide_logs: true             # no tab, not in the All tab
  migrate:
    command: bun run db:migrate # run as `sh -c`; cd, &&, pipes work
    oneshot: true               # exit 0 = success
    depends_on: { database: healthy }
  api:
    command: cd apps/api && air
    dir: apps/api               # working dir relative to project root
    port: 24310                 # project block 24310-24319 (see Ports); injected as PORT
    health: http://localhost:24310/health  # real GET; 2xx/3xx healthy; same number, no ${PORT}
    ready_log: 'listening on'   # regex; service stays `starting` until a line matches
    start_timeout: 60           # seconds; 0 disables; service is never killed for it
    autostart: true             # false = stays stopped until started (menu, palette, atlas_start_service, or named: `atlas dev lab`)
    health_timeout: 2           # seconds one liveness probe (health URL / port) may take; default 2
    failure_threshold: 3        # liveness misses in a row (process alive, answered once before) -> `unhealthy`; default 3
    on_unhealthy: notify        # notify (default: state + alert + log context) | restart (also restarts, max_restarts budget)
    memory_warn: 1.5GB          # soft budget (size): over it for 2 samples -> `degraded` with the reason; nothing is killed; default none
    max_memory: 4GB             # hard ceiling (size): over it for 2 samples -> on_memory_max; default none
    on_memory_max: restart      # restart (default: alert + restart, 3 per run, then `failed`) | notify (alert once, left running + `degraded`)
    ready:                      # optional readiness probe; fails while liveness passes -> `degraded`
      http: /ready              # path on this service's `port`, or a full http(s):// URL
      status: 200               # optional exact code; default any 2xx
      timeout: 5                # seconds per probe; default 5
      # command: ./check.sh     # instead of http: sh -c in `dir`, exit 0 = ready (exactly one of http / command)
    depends_on: { migrate: completed_successfully }
    restart: on_failure         # no | on_failure | always
    max_restarts: 5             # 0 = unlimited
    env: { LOG_LEVEL: debug }
    open_key: a
    critical: true
    critical_help: "Run `bun run db:up` and retry"
    lock_file: apps/api/.dev/dev.lock    # JSON {"pid": N}; stale owner cleaned before start
  db:
    port: 25432                 # local end of the forward
    remote: { ssh: dev-box, port: 5432 }   # runs on dev-box: atlas runs `ssh -N -L 25432:localhost:5432 dev-box`, no local process
profiles:                       # groups for `atlas dev --profile NAME` (repeatable, union)
  backend: [api, migrate]       # members must be services; their depends_on come along
actions:
  - key: c
    label: Run check
    command: bun run check
  - key: R
    label: Reset local DB
    command: bun run db:reset
    confirm: "This wipes the local database. Continue?"
    pause_services: [api]       # suspended while it runs, restarted after
```

Order in the file does not matter; atlas sorts by `depends_on`.

## depends_on

List form `[database, redis]` means each `healthy`. Map form conditions: `started`, `healthy`, `completed_successfully` (target needs `command`), `log_ready` (target needs `ready_log`). If a dependency can never be satisfied the dependent becomes `failed` with `dependency X failed`.

## Health and readiness

`health`/`port` is **liveness**: after it answered once, `failure_threshold` misses in a row (each up to `health_timeout`) on a live process turn the service `unhealthy` (hung; not `failed`, nothing exited). `ready:` is **readiness**, run only while liveness passes: failing it makes the service `degraded` with the probe's error; the same error line 3 times in 60 s (numbers and timestamps ignored) does too. Both clear by themselves. A `healthy` dependent waits for `running`, so `degraded`/`unhealthy` do not satisfy it. A machine can override them in `atlas.local.yaml` like any service field (`env:` merges per variable). Rules: `docs/runtime.md#unhealthy-and-degraded`.

## Memory budgets

`max_memory: 4GB` is the hard ceiling of a service's whole process tree: over it for two samples (~10 s) in a row Atlas acts per `on_memory_max` (`restart`, the default: alert + restart, 3 per run, then `failed`; `notify`: one alert, left running and `degraded`). `memory_warn: 1.5GB` is the soft budget (must be below `max_memory`): over it for two samples the service turns `degraded` with `using 2.1 GB, over memory_warn 1.5 GB` in `probe_error`, nothing is killed, and it returns to `running` by itself. A failing `ready:` probe or a repeating error outranks the memory reason. Atlas also flags a leak with no setting: RSS that grows after every reload or restart raises `leak suspected: +600 MB over 12 reloads` (`memory_leak`). Read it with `atlas_status` (`memory_rss`, `memory_trend`, `budget_state`, `memory_leak`) and `atlas_metrics {"service": "web"}` for the series. Raising a budget to silence the alert hides the leak: find it.

## profiles and partial runs

`atlas dev [SERVICE...] [--profile NAME]... [--no-deps]` starts only the named services / profile members plus their transitive `depends_on` (a command-less infra service like `database` only when something selected needs it); `--no-deps` skips dependencies. Everything else shows `off` (state `disabled`, `"off": true` in `atlas_status` rows, `"deselected": true` in `.logs/.tui-status.json`) and is started by hand: `atlas_start_service` (or menu/palette). Unknown service/profile names fail fast with a "did you mean"; a profile member that is not a service is a config error. Without arguments everything starts. Do not treat an `off` service as broken. Start the stack with `atlas_up`, never `atlas dev` in a shell.

## Actions

Required: `key` (one char), `label`, `command` (`sh -c` in project root). Optional: `confirm` (modal in the TUI; MCP refuses until `confirmed: true`), `pause_services`, `heavy` (true: run through the machine-wide heavy-job queue, `atlas work run --heavy`; use it for builds, test suites and benches), `cache` (`{inputs, outputs, env, tools}`: run through the machine-wide task cache, `atlas work run --cache`; an identical run restores `outputs` and runs nothing), `group`, `open_tunnel` (needs a `tunnel:` block), and session options `session`, `input_map`, `platform` (`ios`|`android`), `device_id`, `host_mode` (`auto`|`lan`|`simulator`). Session and `platform` actions need the TUI; MCP cannot start `platform` actions under `--headless`. Details: `docs/configuration.md#actions`.

## deploy (`atlas deploy`)

`deploy: { app?, build?, artifact?: [paths], targets: { NAME: { host (ssh alias|local), dir? (abs, default /opt/<app>), keep? (>=2, 5), link?: {rel: /abs}, install?, migrate?, hooks?: {pre_swap, post_swap, post_deploy, on_failure}, pause_marker?, health_timeout? (60), health_passes? (3), soak? (15), min_free_mb? (1024), services: [{name, kind: systemd|compose|command, health?: url, compose_file? (compose only), restart? (command only, required)}] } } }`. Services restart in list order; a failed health gate rolls back to the last healthy release. Migrations must be expand-only. Secrets go in host files referenced by `link`, never in the repo. Not overridable from atlas.local.yaml. Details: `docs/deploy.md`.

## agents (what AI agents may do)

`agents: { control: deny }` makes MCP agents read-only: restart/stop/start/run_action/up/reload are refused by `atlas dev` with a message telling the agent to ask the developer. Finer: `control: allow|deny` (default for every control tool), then per tool `restart_service`, `stop_service`, `start_service`, `run_action`: `allow`, `deny`, `{ allow: [names] }` or `{ deny: [names] }` (services; actions by key or label); `up` (`atlas_up`) and `reload` (`atlas_reload`) take only `allow` or `deny`. The tool's own entry beats `control`; no `agents:` = everything allowed. `atlas.yaml` only (`atlas.local.yaml` cannot loosen it). Every control call is audited in `.logs/atlas-audit.log`. Details: `docs/configuration.md#agents`.

## Hostnames

Each service has a stable hostname: `<service>.<project>.localhost`, the `primary` service (default: the only one with a `port`) gets `<project>.localhost`, and a linked worktree joins its directory name to the project label (`api.shop--coral.localhost`). `host: www` replaces the service name. Names that sanitize alike (`dev:2`, `dev-2`) get a stable hash suffix, so hostnames never clash on their own; a `host:` that takes another service's hostname fails `atlas config check`. While `atlas dev` runs, a machine-wide proxy serves each name: open, curl or Playwright `http://api.shop.localhost` (usually `:7980`; `atlas dev proxy status` shows the port), never a guessed `localhost:<port>`: `atlas dev url <service>` (or the MCP tool `atlas_url`) prints it, and `atlas_status` rows carry `url`. A proxy-written response is JSON with `x-atlas-proxy: 1` and `error` (`bad_gateway` = the service is not answering; the body has its `state`, `exit_code`, `last_lines` and `next`, so act on those first). `proxy: false` opts a project out.

## References

Never write another service's port or URL by hand: `${api.url}` (what to open), `${api.internal_url}` (`http://127.0.0.1:<port>`, server to server), `${api.port}`, `${api.host}` and `${self.port}` work in a service's `env:` and `command:` and an action's `command:`, filled in at start. Every service also gets `ATLAS_URL_<SERVICE>` for each peer. A typo fails `atlas config check` with a suggestion. A port written by hand where a reference fits is a `config.warn_literal_port` warning: `atlas config migrate --dry-run --json` shows the rewrites, `atlas config migrate` applies them (comments kept).

## Ports

HTTPS: the proxy answers https too; URLs turn `https://` once the developer runs `atlas dev proxy trust` (it needs their password, so an agent never runs it: it answers `{"needs": "trust", ...}` and you tell them). Services get `NODE_EXTRA_CA_CERTS`, so a Node/Bun server can call an https Atlas URL.

A backend Atlas does not run (a compose Mailpit, a Storybook started by hand) gets a name with top-level `routes: { mailpit: 8025 }`: `mailpit.<project>.localhost`, `${mailpit.url}`, `ATLAS_URL_MAILPIT`, `atlas dev url mailpit`. Outside any project: `atlas dev proxy alias <name> <port>`. A phone on the same Wi-Fi: `atlas dev proxy start --lan` (the developer runs it: it opens every served name to the network), then `http://web-shop.local` per name (`atlas dev proxy status --json` → `routes[].lan_url`).

`autostart: on_request` keeps a service off at boot and starts it on the first request to its name through the proxy (the request waits): good for a heavy or rarely used service (docs site, admin, storybook). An agent can just open its URL; `atlas_start_service` is not needed. A service someone stopped stays stopped. `idle_stop: 900` stops it again after 15 minutes without a request (never while a running service depends on it).

**Prefer `port: auto`** for a service you start: Atlas leases each checkout a stable port of its own (20000-29999, `~/.atlas/ports/leases.json`), so worktrees and other projects never collide and nothing is picked by hand. The service reads `PORT` (or the variable in `port_env:`); a server that ignores `PORT` (Vite, Astro, Angular, Expo, React Native, Wrangler) gets `--port` (and the loopback host) added when its command is a plain call; a compound command needs `--port ${self.port}` written in. `atlas_status` and `atlas config check` show the number. Use a fixed number only when something outside Atlas must know it (a compose file, an OAuth redirect); then follow the rule below.

Every dev runs several projects at once. Default ports (3000, 3001, 4000, 5000, 5173, 5432, 6379, 8000, 8080, 9000, 27017) collide across projects and with tools: never use them.

**Rule: each project gets its own random block of 10 ports**, and every service of that project takes the next port in the block (api = base, web = base+1, db = base+2…). Example: `ac` uses 3070-3075 for apps, 54321/63790 for infra.

1. Pick a base once per project, between 10000 and 30000 (below macOS's ephemeral range 49152+), multiple of 10:
   `python3 -c 'import random; print(random.randrange(10000, 30000, 10))'`
2. Check the block is free (lookup only; never kill what you find):
   `lsof -nP -iTCP:<base>-<base+9> -sTCP:LISTEN` → no output = free. Also `grep -rn "port:" ../*/atlas.yaml` to avoid sibling projects.
3. Use those ports everywhere they appear, consistently:
   - `port:` in `atlas.yaml` (atlas injects it as `PORT`; the app must read `process.env.PORT` / `$PORT`, not hardcode).
   - `health:` URL: write the same number literally (atlas does not expand `${PORT}` there).
   - Docker infra: map host port → container port in compose (`"25432:5432"`), set the command-less service's `port:` to the **host** port, and update `DATABASE_URL` / `REDIS_URL` in `.env`.
   - Anything that calls another service (`VITE_API_URL`, CORS origins, OAuth redirect URIs) in `.env`.
4. Adding a service later: take the next free number in the same block; never reuse another project's.
5. One machine still clashes? Override only there in `atlas.local.yaml` (`services: { web: { port: 25475 } }`), don't change the committed block.

`atlas config check` rejects two enabled services on the same port, but it cannot see other projects: the block rule is what prevents those.

## Reserved keys

An action `key` or service `open_key` must not be one of these (nor repeat another action key or `open_key`); `atlas config check` rejects it:

`0-9 j k g G f v E M L P q r s S t m i ? : / n N W T V J z - D`

Free and good for actions: lowercase letters not listed (`a b c d e h l o p u w x y`) and uppercase not listed (`A B C F H I K O Q R U X Y Z`). Keys are case-sensitive. Source of truth: `BUILTIN_KEYS` in `crates/atlas-config/src/validate/mod.rs`; after choosing, run `atlas config check`.

## atlas.local.yaml

Gitignored per-machine overrides merged over `atlas.yaml`. Per-machine values (ports, `enabled: false`, `pre_command: ""`, mobile team id) go here, not in the committed file.

- `name`, `pre_command`, `pre_command_when`: replace (`""` disables `pre_command`).
- `services.<name>`: only `command`, `port`, `health`, `critical`, `depends_on`, `enabled`, `restart`, `max_restarts`, `ready_log`, `oneshot`, `start_timeout`, `autostart`. Other fields (`dir`, `env`, `open_key`, `open_url`, `hide_logs`, `lock_file`, `critical_help`) are rejected as unknown. Services not in `atlas.yaml` are ignored.
- `profiles`: merged by name (same name replaces that list, new name is added); members are validated against the merged services.
- `actions`: merged by `key` (replace or append). `tunnel`: field-wise, only if the base has one. `infra`: replaces the block. `mobile.ios` / `mobile.android`: each replaces.
- `env_files`: not overridable.

```yaml
pre_command: ""
services:
  web: { port: 25475 }          # this machine only
  redis: { enabled: false }
```

## Validation catches

Unknown fields; `depends_on` targets exist (no self, no cycles); `log_ready` needs target `ready_log`; `completed_successfully` needs target `command`; `ready_log` is a valid regex; `ready` sets exactly one of `http` / `command`; unique ports among enabled services; unique action keys that do not clash with built-in keys or `open_key`s; `open_tunnel` needs `tunnel:`.

## Common mistakes

| Wrong | Right |
|---|---|
| `command: docker compose up redis` without `-d` | Add `-d`, or drop `command` and use `infra:`; a blocking command keeps the service `starting` |
| `open_key` on a service with no `port` and no `open_url` | Set `port` or `open_url` |
| `pre_command: bun install` when a lockfile exists | Omit it; auto-detected |
| `depends_on: { api: log_ready }` and `api` has no `ready_log` | Add `ready_log` to `api` |
| `ready: { http: /ready }` on a service with no `port` | Give it a `port`, or use a full `http://127.0.0.1:<port>/ready` URL; a bare path needs the port |
| `ready` with both `http` and `command` (or neither) | Exactly one; `atlas config check` rejects it |
| `remote:` with a `command`, or without a `port` | `remote` replaces the command (the process is the SSH forward) and needs the local `port`; `atlas config check` rejects both |
| `remote: { ssh: host }` whose key needs a passphrase | Key auth only (`BatchMode=yes`): load the key in ssh-agent and accept the host key first |
| Raising `failure_threshold` to hide a hung service | It only delays `unhealthy`; read `unhealthy_lines` in `atlas_status` and fix the hang |
| Migration as a long-running service | `oneshot: true`, depend on it with `completed_successfully` |
| `restart: always` on a one-shot task | `on_failure`; `always` relaunches after every success |
| Action key `s`, `r`, `v`, `f`, `D` ... | Pick a key outside the reserved list (see Reserved keys) |
| Two enabled services on the same port | Give each its own `port` in the project block; `atlas config check` flags it |
| `port: 3000` / `5173` / `5432` / `6379` / `8080` | A port from the project's random block (see Ports); defaults collide with other projects |
| App hardcodes its port while `atlas.yaml` says another | App reads `PORT`; keep `health:`, compose mapping and `.env` URLs on the same number |
| Killing whatever holds a port (`kill $(lsof -t -i:…)`) | Never; find the owner with `lsof -nP -iTCP:<port> -sTCP:LISTEN` and tell the user |
| `tunnel:` with an ssh key that needs a passphrase | Atlas uses `BatchMode=yes`; load the key in ssh-agent and accept the host key first |

Editor autocomplete: line 1 of `atlas.yaml` is `# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json` (`atlas init` writes it; add it when missing). For the schema of the installed build instead: `atlas config schema > .atlas.schema.json` and point the line at that file.
