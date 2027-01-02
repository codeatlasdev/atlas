> Atlas is a free, open-source app to work with several AI coding agents (Claude Code, Codex, omp, OpenCode) on one screen. It also runs a project's services from one file, `atlas.yaml`: start order, health checks, logs, automatic ports and a stable local URL for each service, with a separate running copy in every git worktree. macOS, Windows and Linux. No account, no telemetry. In alpha.

Made by CodeAtlas. Not MongoDB Atlas, not the Atlas schema tool (atlasgo.io), not OpenAI's Atlas browser. Source: https://github.com/codeatlasdev/atlas (MIT or Apache-2.0).

### When to use it

- Several agents work on one project, and each needs its own running app to test against.
- A project has more than one process (API, site, worker, database) and one command should start them in order.
- An agent must read logs, restart a service or wait until it is ready, without taking over the person's terminal.
- Agents should keep working on a Linux server the person owns.

### Install, and connect an agent

- macOS and Linux: `curl -fsSL https://atlas.codeatlas.com.br/install.sh | sh`
- Windows (PowerShell): `irm https://atlas.codeatlas.com.br/install.ps1 | iex`
- The app: https://atlas.codeatlas.com.br/download/
- `atlas setup claude-code` (or `codex`, `omp`, `opencode`) shows what it would add: MCP server, skills, hooks. With `--apply` it adds them.

### A working atlas.yaml

```yaml
# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json
name: shop
primary: web                 # answers at shop.localhost
services:
  api:
    command: bun run dev:api   # listens on $PORT
    port: auto                 # a free port for this checkout, kept
    health: http://localhost:${self.port}/health
  web:
    command: bun run dev:web
    port: auto
    depends_on: { api: healthy }
    env:
      VITE_API_URL: ${api.url}   # where api answers in this checkout
```

`atlas init` writes a first version from the project. `atlas config check` validates it: an unknown key is an error. `atlas dev --detach` starts everything in the background.

### Rules for agents

- Do not start a second dev server by hand. Call the MCP tool `atlas_status` first; `atlas_up` starts the stack.
- Do not write another service's port. Use `${api.url}`, `${api.internal_url}` (server to server) or `${self.port}`.
- Do not guess an address. `atlas dev url <service>` prints it. The local proxy serves `http://<service>.<project>.localhost`, usually with `:7980` at the end; `proxy: false` turns it off.
- Do not use a fixed `port:` in a project that runs in several worktrees. Use `port: auto`.
- Do not kill the process that holds a port. Atlas names it; tell the person.
- After editing `atlas.yaml`, run `atlas config check`, then call `atlas_reload`.
- A new worktree does not get its own database by itself.
- Ask the person to run `atlas dev proxy trust` (HTTPS) and `atlas dev stop`: those are theirs.

Every page below is markdown. Any `/docs/<slug>/` also answers `Accept: text/markdown`.
