# 60-second recording: two agents, two running stacks

Not recorded yet. One terminal, two panes side by side, 100x30 each, no narration track: the captions below are on screen.

## Before the take (not filmed)

A small repository with `api` and `web` (Bun or Node), `atlas.yaml` committed with `port: auto`, `health:` on `api`, `depends_on` on `web` and `env: { API_URL: "${api.url}" }`; the web page prints the name of the folder its api runs in. `atlas setup claude-code --apply` done. A second worktree `../shop-fix` with dependencies installed and already trusted by the agent.

## The take

| Time | Screen | Caption |
|---|---|---|
| 0:00 | left pane in `shop/`, right pane in `shop-fix/`; `git worktree list` | One repository, two worktrees, two agents. |
| 0:06 | both: `claude`, then "start the stack and give me the URLs" | |
| 0:12 | both call `atlas_up`; services go to running | Each worktree starts its own services, in order. |
| 0:22 | both answers list different ports | Own ports. Nothing to configure per agent. |
| 0:28 | browser, two tabs, the two web URLs; each names its folder | Two apps running. |
| 0:36 | right agent: "make /health return 500 and tell me what happens" | |
| 0:44 | it edits, calls `atlas_restart_service`, then `atlas_logs` | It restarts its own service and reads its own logs. |
| 0:52 | left browser tab reloads, still fine; left `atlas_status` all running | The other agent is not touched. |
| 0:58 | `atlas.codeatlas.com.br` | |

Cut waiting time, never output. Times are a target: on a busy 12-core Mac, `atlas_up` of a two-service sample took 14 to 24 seconds (2026-12-23).
