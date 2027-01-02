---
title: "CLI reference"
description: "Every atlas command, flag and exit code, with `--json` output for scripts."
---

# CLI reference

```text
atlas <command> [options]
```

Global: `-h/--help` on every command, `-V/--version` on `atlas`.

Two forms need no subcommand:

```text
atlas <path>            # open a folder or file in Atlas Desktop
atlas -- <cmd...>       # run a command as a service of this folder's stack
```

### `atlas <path>`

`atlas .`, `atlas ~/code/api`, `atlas src/main.rs`. The path opens in Atlas Desktop: a folder is opened as a project, a file opens **its** project (the nearest folder with an `atlas.yaml`, else the nearest with `.git` or a `package.json` / `Cargo.toml` / `pyproject.toml` / `go.mod`, else the file's own folder) and then the file in the editor. A folder with no `.git`, `atlas.yaml` or manifest opens as a [plain folder](desktop.md#plain-folders) (explorer and editor, no services). A text file with no project above it, such as `atlas ~/Downloads/notes.md`, opens in the desktop's [light editor](desktop.md#opening-a-single-file) and adds no project. No `atlas.yaml` is needed. If Atlas Desktop is running the path goes to it; otherwise the app is started with the path and opens it on launch (install it first with `atlas app`).

**A subcommand always wins.** `atlas dev` runs the subcommand even when a folder named `dev` exists; open that folder as `atlas ./dev`. Any other first word is a path only if it is `.`, `..`, contains a path separator, or exists on disk; otherwise it is a typo and fails as it always did (`atlas devv` → `error: unrecognized subcommand 'devv'` + `tip: a similar subcommand exists: 'dev'`, exit `2`). `atlas` alone prints the help.

### `atlas -- <cmd...>`

```text
atlas -- bun dev
atlas -- node -e "require('http').createServer((q,s)=>s.end('ok')).listen(4123)"
```

Runs the command as an **ad-hoc service** of the stack of the current folder (its [project root](#atlas-path)): supervised like any service (logs in `.logs/<name>.log`, port probe when the command names one with `--port N`, `PORT=N` or `.listen(N)`, restart/stop from the TUI, Desktop and MCP). It is **not** saved to `atlas.yaml`. The name comes from the command (`bun dev` → `bun-dev`; flags and quoted code are left out; a taken name gets `-2`, `-3`…). One argument is taken as a ready command line (`atlas -- "bun dev"`); several are quoted for the platform shell (`cmd.exe` on Windows). If a background runner already owns the root the service is added to it live; if nothing runs, the stack is started in the background (like `atlas dev --detach`) with the ad-hoc service included. If a TUI owns the root (it cannot take services live) the command fails and says so: `atlas dev stop`, then run it again. A TUI attached to a runner shows ad-hoc services that were there when it attached.

| Command | Purpose |
|---|---|
| [`work`](#atlas-work) | see who is doing what, start, check and land a change |
| [`dev`](#atlas-dev) | run this project: services, logs, addresses (`status`, `stop`, `url`, `share`, `proxy`) |
| [`deploy`](deploy.md) | ship a release to a server, with a way back |
| [`chat`](#atlas-chat) | talk to the agents of your projects |
| [`agent`](#atlas-agent) | the coding agents on this computer: helpers, and messages between them |
| [`channel`](#atlas-channel) | one conversation with several agents |
| [`term`](#atlas-term) | see and drive their terminals |
| [`crew`](#atlas-crew) | agents that live on a server |
| [`setup`](#atlas-setup) | connect Claude Code, Codex, OpenCode or omp to Atlas |
| [`app`](#atlas-app) | open Atlas, its browser, a file or a diff |
| [`machine`](#atlas-machine) | what the computer is busy with: heavy jobs, memory, disk |
| [`update`](#atlas-update) (alias `up`) | update Atlas |
| [`doctor`](#atlas-doctor) | find what is wrong and how to fix it |
| [`init`](#atlas-init) | add Atlas to this folder |
| [`config`](#atlas-config) | check or explain `atlas.yaml`, change the language |

`atlas help --json` prints every command and flag for an agent: groups, arguments, defaults, values, exit codes, whether it changes something and whether it has `--json` and `--dry-run`. A group typed alone does its most useful thing (`atlas work` is `atlas work status`). Commands `--help` leaves out: [`mcp`](#atlas-mcp), [`hostd`](#atlas-hostd-hidden), [`install`](#atlas-install-hidden), [`skills`](#atlas-skills), [`version`](#atlas-version), [`uninstall`](#atlas-uninstall), [`link` / `unlink`](#atlas-link--unlink).

The spellings of earlier releases keep working: `run` is `work run`, `wt` is `work` (`create` is `new`, `rm` is `done`), `heavy` is `machine queue`, `cache` is `machine cache`, `proxy`, `url`, `share` and `down` are under `dev` (`down` is `dev stop`), `desktop` is `app`, `browser` and `file` are under `app`. A wrong word is answered with the command that was meant.

On any command except `update` and `mcp`, Atlas checks for a new release in the background (with `curl`, no GitHub API calls; for the [release channel](#atlas-update) you follow; at most every 6 hours, cached in `~/.atlas/.update_check` together with the channel it was computed for, so switching channel discards it; long `atlas dev` sessions keep re-checking). Only a *newer* release is ever announced, never a downgrade. When a newer release exists:

- **Before the TUI starts** (`atlas dev` only, see [Update prompt](#update-prompt-atlas-dev)) Atlas asks whether to update now;
- **Inside a running TUI** a modal asks `Atlas v<new> available — update when you quit?` (Enter = yes, Esc = not now; once per version per session). Accepting shows `⬆ on exit` in the sidebar brand row; after the TUI exits, the services are stopped and the terminal is restored, Atlas runs the update and prints the result (it does not restart). Attached to a runner (`atlas dev` against `--detach`) the runner keeps the old version until `atlas dev stop && atlas dev --detach`. A plain green `⬆` marks an available update you have not accepted;
- after the command finishes (including when you quit the TUI without accepting), if stderr is a terminal, a banner is printed:

```text
────────────────────────────────────────────────
 ⬆ Update available
 atlas v0.3.27 → v0.3.28   Run: atlas update
────────────────────────────────────────────────
```

Errors are printed as `error: <message>` (plus `caused by:` lines) and exit `1`.

## `atlas work`

The life of a change: see (`status`, `affected`), start (`new`, `path`), while you work (`run`, `save`, `check`), deliver (`land`, `done`) and tidy (`restore`, `clean`). `atlas work` alone is `atlas work status`.

### `atlas work status`

```text
atlas work status [--all] [--json]
```

What is going on in the repository of the current folder, one row per git worktree and per open pull request that has none. Each row says who holds the worktree (the lock's agent session, person or Atlas) and whether they are there, what the agents inside are doing, the uncommitted files and unpushed commits, how far behind the base branch, the pull request and its CI, **who else changes the same files**, and **one next command**. Rows marked `!` need a person: they are yours, or their holder is gone.

The table fits a screen, in groups: **your worktree** in full; **working** (somebody is there), one line each, with a warning when somebody there would conflict or has the same file uncommitted; **needs you**, at most eight; then how many are **idle** (nobody to act on them, or untouched for 7 days with nothing only on this disk) and how many **can be removed**. A branch whose head a pull request merged into the base branch contains (a batch, a squash under another name) has landed. A clean row you may act on shows the proof `atlas work check` left of its tree (`proof` in JSON): pushed with no pull request, the next command is `atlas work land` with a proof and `atlas work check` without. `--all` prints every row in full; `--json` always has every row, with its `group` and `last_activity`. (`atlas dev --status` is something else: the running stack.)

- **Same files.** Only between worktrees that are alive or were worked in within 7 days, and not landed. Those whose changes (commits since the merge base, plus uncommitted files) share a file name each other. `git merge-tree` then tests whether the two heads would conflict, without touching any folder; uncommitted files are listed as not tested.
- **Read live.** Only what two commits say of each other (never changes) is kept, by their ids, in `.git/atlas-status-cache.json`. The sources: git, the processes, hostd (when it is running; it is never started), GitHub through `gh`, the heavy queue, the disk and the failed services of `atlas dev`. A source that cannot be read is listed (`missing` in JSON) and the rest is still shown. Git is not fetched: "behind" is as of your last fetch.
- **Exit code** `0`, unless the repository itself cannot be read (`1`, `{ok: false, code: "status.no_repository", ...}`).
- **`--json`** prints one document with stable keys, `{ok, base, rows[], machine, missing[]}`; each row has `next`, `why`, `why_code` and `needs_person`. The MCP tool [`atlas_work_status`](mcp.md#atlas_work_status) returns the same document.

An agent session that starts in a worktree with changes is told, in at most five lines, about up to three worktrees (alive, or worked in within a day) that change files under the same folders. It has 300 ms for this and says nothing when it cannot finish.

### `atlas work affected`

```
atlas work affected [--base <ref>] [--json]
```

What the change affects: the same answer as the MCP tool [`atlas_affected`](mcp.md#atlas_affected).

### `atlas work new` to `clean`

```text
atlas work new <name> [--from REF] [--open [--agent omp|claude|codex|blank] [--prompt TEXT]] [--dry-run]
atlas work ls
atlas work path <name>
atlas work save [<name>] [--local] [--dry-run]
atlas work done <name> [--dry-run]
atlas work restore <name> [--dry-run]
atlas work clean [--apply] [--idle HOURS]
atlas work adopt [--dry-run] [--dead-sessions]
atlas work set <id> [--name N] [--comment C] [--unread true|false]
atlas work current [PATH]
atlas work tidy [--apply] [--projects]
atlas work untidy
atlas work seed --from <checkout> --to <worktree>
```

All of them take `--json`; `new` to `adopt` also take `--repo <path|name|id>` (default: the repository of the current folder). Only `set`, `current` and `new --open` need Atlas Desktop.

`new` makes a worktree that is ready to work in and prints its path: the branch, `worktree.shared`, `worktree.seed`, the next free port offset and `worktree.setup`. It uses all cores for the checkout and fetches `origin` only when the last fetch is older than 5 minutes (the answer says how old it is). **`wt new` runs the project's install.** Without a `worktree.setup`, it runs `bun install --frozen-lockfile` or `pnpm install --frozen-lockfile` (also `restore`) in every folder with a tracked lockfile where another checkout has `node_modules`, all at once, when the manager has a shared store (pnpm, Bun's global store); lifecycle scripts and an in-tree `.npmrc` apply as in your own checkout. A failed install is in the answer (`setup: {ok, folders, message}`) and the worktree stays. Without a shared store (npm, yarn), `node_modules` is cloned. A declared `setup` runs alone. `target/` is cloned from the checkout with the most recent build. Running it again answers with the same one (and finishes it, if a run before failed). A `<name>` with a `/`, or of an existing branch, is the branch; any other gets your branch prefix. The worktree is locked for the caller: `owner=session:<id>` for an agent session (omp, Claude Code, Codex), `human:<user>` for a person. The database is not isolated: every worktree uses the same one.

`<name>` is a branch or the folder name of a worktree. `ls` and `path` read git, so worktrees Atlas did not make show up too.

`save` sends the uncommitted work, untracked files included, to `refs/heads/backup/<branch>` on the remote `origin` through a scratch index: HEAD, the index and the files do not move. Files that are secrets by name and that git does not have are named and never sent: `.env*`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.keystore`, `*.jks`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*` (not `.pub`), `.npmrc`, `.netrc`, `.pypirc`, `credentials*.json`, `service-account*.json`. Any other untracked file goes, so on a public repository look first, or use `--local`: the ref stays on this disk. So it does without a remote, and the answer says so.

`done` removes a worktree only with proof, in this order: it is clean and HEAD is in a merged pull request (its own, or a batch that contains it) or on the remote; its content is already on the base; or a `save` holds the same tree. It refuses an open pull request (seen through `gh`, when it is there), a secret that exists only there (the list above), a process inside, somebody else's lock and another worktree inside. The branch stays. Ignored files no command makes again are moved to `~/.atlas/work/<repo>/removed/` for 14 days, and `restore` brings them back with the rest. Only `node_modules`, `target`, `.svelte-kit`, `.astro`, `.turbo`, `__pycache__`, `.dart_tool` and `CACHEDIR.TAG` folders are deleted as output; `dist` or `.wrangler` are kept like any other. A `done` that was killed midway is put back by `restore` or by the next `done`. On a clone that never had the worktree, `restore` uses the save.

`gc` lists, by name, what can be removed and why, what gives space back and how much (blocks shared with a clone are not counted), and counts by reason what stays; `--apply` does it, saying each as it goes: landed worktrees go through `done`; those nobody worked in for 24 hours (`--idle HOURS`) only lose `node_modules` and folders tagged `CACHEDIR.TAG`. `adopt` moves worktrees made elsewhere into the home.

A refusal exits 1; with `--json` it is `{"ok": false, "code": "wt.dirty", "message": "...", "next": "atlas work save x"}`.

`seed` clones the `target/` of one checkout into another, copy-on-write, without the builds of its own code ([Seeding](configuration.md#seeding-seed)). It prints JSON (`seeded`, `skipped`, `ms`).

`tidy` keeps the list of projects and worktrees true to git and the disk. It is a dry run unless `--apply`, and it only edits Atlas's records: no folder, branch or git worktree is deleted. A worktree leaves when its repository answers, git no longer lists it (or lists it as prunable) and the folder is gone. Unmounted volumes, folders that cannot be read, locked worktrees and SSH checkouts are kept (the CLI does not ask SSH hosts; Atlas Desktop does). Worktrees listed under a subfolder project move to the repository's root project. `--projects` also drops projects whose folder is gone for sure. `untidy` takes back the last applied run.

**Where they go.** `new` (and the phone) puts a worktree in `~/.atlas/worktrees/<repo>/<name>`, or in the folder of Settings → Workspaces. A second repository with the same folder name gets `<repo>-<id>`, a taken name gets `-2`, and a volume with under 1 GB free is refused.

**Locks.** Atlas Desktop and the phone create worktrees locked as `owner=app:atlas <name>`, and `new` locks them for its caller, so a `git worktree remove --force` run by anybody else is refused by git. A person's `done` also releases Atlas's own lock; an agent's does not. Nobody removes a worktree locked by somebody else: whoever holds the lock releases it with `git worktree unlock`. Worktrees made before Atlas locked its trees have no lock and keep working; nothing is migrated. Crew task trees in a crewmate's own clone belong to hostd and are not locked.

### `atlas work run --heavy`

```text
atlas work run --heavy [--label <NAME>] [--no-nice] -- <cmd...>
atlas work run --heavy --detach [--json] [--owner-pid <PID>] [--label <NAME>] -- <cmd...>
atlas machine queue wait <ID> [--timeout <SECONDS>] [--json]
atlas machine queue status [--json]
atlas machine queue check [--json] -- '<command line>'
```

Run a heavy command (a build, a test suite, a bench) through the **machine-wide queue**: every project, worktree, agent and shell on the machine shares it, so five agents starting their suites at once never push the load or the memory past the cap. At most N jobs run at the same time (default `min(cores / 2, GB of memory / 8)`, at least 1); the rest wait in arrival order (first come first served, nobody overtakes) and start the moment a slot frees. The command runs as a child with your stdin/stdout/stderr, under `nice -n 10` on Unix (`--no-nice` keeps its priority), and its exit code is `atlas run`'s (`128 + signal` when a signal ended it). Ctrl-C/SIGTERM while queued leaves the queue (exit `130`, the command never runs); while running the signal is passed to the command. A single word is a shell command line (`atlas work run --heavy -- "bun run check && bun test"`), several are an argv.

- **Slots:** `ATLAS_HEAVY_SLOTS` (positive integer), else `heavy.slots` in `~/.atlas/config.json` (`{"heavy": {"slots": 3}}`), else `min(cores / 2, memory in GB / 8)`, at least 1: 12 cores and 24 GB give 3 slots, 16 GB gives 2, 8 GB gives 1 (a cold build of a large workspace peaks near 8 GB, so memory, not only cores, caps how many run together).
- **Load gate:** a job waits for load only while another job of the queue runs, and never when none does: the gate only staggers heavy jobs. Waiting would not take away load the queue did not start. Beside running jobs, the next in line waits until the load is below `ATLAS_HEAVY_MAXLOAD` (default: `0.75 * cores`; `0` turns the gate off) plus each running job's share of the cores, at most `ATLAS_HEAVY_WAIT` seconds (default 120), then runs anyway with a warning. The load is the lower of the 1 and 5-minute averages, so a build that has ended holds nobody. A job held by a gate takes no slot and keeps its turn. Windows has no load average, so the gate is off there.
- **Memory gate:** it also waits while less than `ATLAS_HEAVY_MINMEM` percent of memory is free (default `20`; `0` turns the gate off; also `heavy.min_mem_pct` in `~/.atlas/config.json`, the environment wins). Free memory is `kern.memorystatus_level` on macOS (the kernel's own pressure figure), `MemAvailable / MemTotal` on Linux and `GlobalMemoryStatusEx` on Windows; a machine that cannot tell has no memory gate. A job held by memory says so and waits for as long as it takes (Ctrl-C ends the wait): it never starts into a short memory, which is how two test suites froze a 24 GB Mac. Only the load gate gives up after `ATLAS_HEAVY_WAIT` seconds. Memory is checked before load: a full machine freezes, a busy one only slows down.
- **Memory pressure and peaks:** the memory gate also holds a job while the OS reports pressure (macOS `kern.memorystatus_vm_pressure_level`, Linux `/proc/pressure/memory`, Windows the commit charge against its limit), while swap gains more than 256 MB a minute (old swap that does not grow holds nobody; Windows has no swap reading), and while its expected peak does not fit in the available memory, after what running jobs may still take. A job that would run alone is never asked for more than half of the machine (a third when it has no history), so it cannot wait for memory the machine can never free. The peak is the largest memory its process tree took in the label's recent runs, else 8 GB; on Windows it is not measured and that check is off. `ATLAS_HEAVY_MINMEM=0` turns all of the memory gate off. `atlas machine queue status` (`--json`: `hold`, `held_since`, `owner_alive`, `pressure`) says which gate keeps a job, with its numbers, since when, and whether the process that submitted it is still there; a signal that cannot be read is `null` and holds nothing.
- **Abandoned jobs:** a job still waiting leaves the queue when the process that submitted it is gone (exit `130`, it never runs), so a killed test runner leaves nothing behind. It stays when it was set to outlive it: started with `nohup` or `setsid`, put in the background by a script (`command &`), detached, or typed at a terminal. A job that has started runs to its end. Windows cannot tell these apart, so there it stays and `atlas machine queue status` says its submitter is gone.
- **Inside a job:** the job's environment has `ATLAS_HEAVY_JOB=1` and `ATLAS_HEAVY_WORKERS` (its share of the cores, the number `CARGO_BUILD_JOBS` gets, for tools that take a worker count as a flag, such as `bun test --parallel=N`). An `atlas work run --heavy` started inside a heavy job runs at once in its parent's slot: a script that queues itself, run by a gate that already holds a slot, would otherwise hold two slots for one piece of work, or wait for ever on its own parent when every slot is such a parent.
- **Submit and wait apart:** `--detach` queues the job in a process of its own and returns at once with its id (`--json`: `{id, label, log, wait}`), so a caller whose tool call has a time limit never loses it. `atlas machine queue wait <id> --timeout <s>` returns the job's exit code when it ended, or exit `75` with `state` (`queued`, with `position` and `eta_s`, or `running`); call it again to keep waiting, which never starts a second run. The output is in `log`, and results are kept for 7 days under `~/.atlas/heavy-results`. The job ends with its owner, the first ancestor that is not a shell (your agent, or your terminal), or `--owner-pid`: it leaves the queue, or its process group is ended, and `wait` says `cancelled` (exit `130`).
- **Limits of a crew server's agent (#710):** an agent of a crewmate gets `ATLAS_HEAVY_DEADLINE` (unix seconds: the end of what its task's `wall_minutes_per_task` still allows) and `ATLAS_HEAVY_MAX_RUN` (seconds one job may hold a slot, the crewmate's `heavy_hold_minutes`). A job stops at the earlier of the two, counted from the moment it has its slot: SIGTERM to the command, SIGKILL after 10 s, exit `124` and a sentence that names the limit; a job still queued at the deadline never starts (exit `124`). The server's own hostd also ends a crewmate's holder that ignores this (see `docs/crew.md`, "CPU, disk and heavy-job limits"). A run without these variables, yours on the server included, is never limited.
- **Build parallelism:** the job's environment caps how many workers each tool starts, so the jobs that run together stay within the machine: `CARGO_BUILD_JOBS` and `UV_THREADPOOL_SIZE` (the thread pool of node/bun tooling) are set to `max(2, cores / slots)` unless you already set them, in which case yours stays. A lone job on a 2-slot machine therefore still gets half the cores for its builds; set `CARGO_BUILD_JOBS` yourself for more.
- **No stale state:** a slot is an OS file lock under `~/.atlas/heavy/` (`ATLAS_HEAVY_DIR` moves it; on a [crew server](crew.md) the queue is the sticky directory `/var/lib/atlas-cm/heavy` instead, which every crewmate, each with its own `$HOME`, and every other account of the server use, so N crewmates share one queue and its slots; a record or lock another user made is only read and locked, each user writes only its own run history (`history-<user>.json`), and a stale one is dropped only because its lock is free, never by its pid) held by the running `atlas run` process, so a job that is killed, crashes or loses its machine frees the slot at once, and its record is ignored the same moment. Each job also writes a small JSON record (pid, user, label, cwd, project, queued_at, started_at).
- `--label` names the job in the queue and in its ETA history (default: the program's name). Atlas keeps the last 8 successful run times per label and shows an ETA from their average.
- `atlas machine queue status` lists who holds the slots and who waits, with ages and ETAs (`--json` is what the MCP tool [`atlas_heavy_status`](mcp.md#atlas_heavy_status) returns).
- In `atlas.yaml`, `heavy: true` (this release and later) on an [action](configuration.md#actions) (and `deploy.build_heavy: true` for [`deploy.build`](deploy.md)) routes it through the queue. `scripts/heavy.ts <cmd>` in this repo is a wrapper over `atlas work run --heavy`.
- **An agent that runs a heavy command directly is answered with the queued form.** A shell command that runs the `command` of an action marked `heavy: true` is refused by the hook `atlas setup` installs (Claude Code, Codex and omp), with the exact `atlas work run --heavy --label <label> -- …` to run instead. Inside a job that holds a slot (`ATLAS_HEAVY_JOB`) nothing changes. The match is word for word (quoting does not matter): a run with more arguments is a narrower one and is left alone, except for the flags that only change output: `--json`, `--quiet`, `--verbose`, `--no-color`. A command that sets `ATLAS_HEAVY_JOB` itself is refused: only a job that holds a slot has it. `atlas machine queue check -- '<line>'` asks the same question: exit `0` when the line may run as it is, `1` when it should be queued (the queued form on stdout; `--json`: `{"queued": "…" | null, "refusal": "…" | null}`).

### `atlas work check`

```
atlas work check [--all] [--base <ref>] [--only <id,…>] [--resume] [--dry-run] [--json]
```

Runs the [`affected.checks`](configuration.md#checks) reached by what changed since the merge base with `--base` (default `origin/main`, else `main`, else `master`), untracked files included. Light checks run at once, heavy ones one at a time through the [heavy queue](#atlas-work-run---heavy), and every one runs also after a failure. A passing check is one line; a failing one shows its last 40 lines, the command that runs only it and the path of its whole log.

- `--all` runs every check. `--dry-run` says which would run and why.
- `--resume` repeats only what did not pass on the same tree. `--only` runs the named checks and never proves the tree.
- `--json` prints one document at the end; progress goes to stderr. A refusal has `ok: false`, a `code` and `next`, a command to paste (or null).

**The proof.** When every check the change reaches passes, the tree (staged, unstaged and untracked files) is recorded as proven for 24 hours in `atlas-proofs/` of the git directory, which every worktree of the clone shares. A second run on a proven tree repeats nothing but the `volatile` checks. A failure removes the proof; a tree that changed while the checks ran gets none. With no `affected.checks` declared, `atlas work check` runs nothing and prints an example made from the project's files.

A check over its `budget` still passes; its outcome carries `check.over_budget`. The list can also come from [`affected.command`](configuration.md#checks).

Exit code 0: passed. 1: a check failed (`check.failed`), cannot run here (`check.cannot_run`) or the run was refused. 2: wrong usage.

### `atlas work land`

```
atlas work land [<branch|pr>…] [--dry-run] [--json]
atlas work land --list [--json]
```

Lands the named branches or pull requests in order (none: the current branch). One landing runs at a time per repository; a second caller waits and says who holds the turn. For each change, in a worktree of its own (never the author's): fetch, merge the base, write the [generated files](configuration.md#land) again, run [`atlas work check`](#atlas-work-check) on the result, and end as [`land.how`](configuration.md#land) says. Only the proven merged tree lands; a base that moves meanwhile starts the change again, three times at most.

Before pushing to the base or merging, every GitHub check of that exact head must be complete and green (a required check that has not started counts as pending). A repository with no checks needs only the proof.

A change that stops does not stop the others: it names its code, its files and the next command (`land.conflict`, `land.check_failed`, `land.checks_failed`, `land.merge_refused`, …) and the exit code is 1. Nothing about progress is stored: after a kill, the same command does only the rest. A check that fails and later passes on the same bytes is reported as `flaky` with both logs. `--list` shows what is not on the base yet, and why: the branches of your worktrees and of open pull requests, asking GitHub once.

At the guard's [strict level](configuration.md#agents), an agent without the person's grant does not merge (`merge`), nor push to a protected base (`push`): the change ends `ready` with `land.no_grant`. A change that edits how it is checked (the `affected:` block, or a file `affected.command` names) says so (`edits_checks`), and there a grant does not count: a person lands it (`land.edits_checks`).

### `atlas work hold`, `release`, `claim`, `known`

```
atlas work hold "<why>" [--for 2h] [--json]
atlas work release [<claimed path|check>] [--json]
atlas work claim <path|glob>… [--why <text>] [--for 1d] [--json]
atlas work known <check|test> "<why>" [--issue N] [--for 30d] [--json]
```

Every computer and person with push access to `origin` sees the same board, with no server: one small JSON in one ref of that remote, `refs/atlas/board`, which only Atlas writes. `status`, `check` and `land` read it; offline they use the last copy and say so.

- `hold`: `land` refuses in every clone, saying who, why and until when. An agent holds for 2 h at most and releases its own; a person releases any.
- `claim`: shows in `status` and in the note an agent reads as it starts. A warning, never a block.
- `known`: a failed check or test says `known since …` beside it. It still fails.

Ended entries leave at the next write; the board keeps 200 at most.

On a repository that is not private on GitHub (or when that cannot be asked: offline, no `gh`, another host) the board names no computer, e-mail or session: only the git name and a random id.

## `atlas dev`

```text
atlas dev [SERVICE...] [--profile <NAME>]... [--no-deps] [-d, --dir <DIR>]
          [-D, --detach] [--headless] [--ci] [--timeout <SECONDS>] [--status]
```

| Flag | Default | Meaning |
|---|---|---|
| `SERVICE...` | all | Start only these services plus everything they transitively `depends_on`. See [Selecting services](#selecting-services). |
| `--profile <NAME>` | none | Start the services of a [`profiles:`](configuration.md#profiles) entry (plus their dependencies). Repeatable; profiles and `SERVICE`s are unioned. |
| `--no-deps` | off | With `SERVICE`/`--profile`: start exactly those, do not pull in dependencies. |
| `-d, --dir <DIR>` | `.` | Project directory (`~` is expanded). It does not need an `atlas.yaml`: without one Atlas [detects](configuration.md#no-atlasyaml-detected-config) the services in memory (from `package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`) and prints `no atlas.yaml: using detected config (…); save it with 'atlas init'`. Nothing is written. |
| `-D, --detach` | off | Start the services in a **background runner** and return: the runner is fully daemonized (own session, stdin `/dev/null`, stdout/stderr in `.logs/runner.log`), holds the project lock and serves the control socket and status heartbeat like `--headless`. Prints `atlas runner started (pid N) · attach: atlas dev · stop: atlas dev stop` and exits `0` once the socket answers. A bad `atlas.yaml` or selection is reported on your terminal and nothing is started. Works with `SERVICE…` / `--profile` / `--no-deps`. If a runner is already up it prints `atlas runner already running (pid N) …` and exits `0` (the selection is not applied to it); if a TUI owns the project it exits `1`. See [Runtime › Runner and attach](runtime.md#runner-and-attach). |
| `--headless` | off | No TUI. Starts services, streams `[name ] line` to stdout and state changes to stderr, stops everything on Ctrl-C / SIGTERM / SIGHUP. Serves the [control socket](mcp.md#how-it-works) so MCP control tools work. |
| `--ci` | off | Start everything, wait until stable, print a JSON report to stdout, stop everything, exit. |
| `--timeout <SECONDS>` | `60` | Maximum wait in `--ci` mode. |
| `--status` | off | Print the state of an already-running `atlas dev` and exit. Reads only; starts nothing. |

Without `--detach`/`--headless`/`--ci`/`--status`, `atlas dev` runs the [TUI](tui.md). **If a runner (`--detach` or `--headless`) already owns the project it attaches to it instead** (same dashboard, services keep running when you leave; see [Attached mode](tui.md#attached-mode)); `SERVICE…` / `--profile` are ignored then, with a toast. If stdin or stdout is not a terminal it prints `atlas dev needs an interactive terminal. Agents/scripts: use 'atlas dev status' or 'atlas dev --ci'.` and exits **2**.

Precedence if flags are combined: `--status`, then `--detach`, then `--ci`, then `--headless`.

### Selecting services

```text
atlas dev web                      # web + everything web depends_on (e.g. api, database)
atlas dev web worker               # union of both, plus their dependencies
atlas dev --profile backend        # members of profiles.backend, plus dependencies
atlas dev --profile backend --profile front   # union of two profiles
atlas dev api --no-deps            # api only; dependencies are NOT started
```

- The selection is the named services (and profile members) plus their **transitive `depends_on`**. Infra services (command-less, port-probed ones such as `database`) are included only when a selected service depends on them; one nothing selected depends on stays off. With no `SERVICE` and no `--profile`, everything starts as before. When `infra:` (docker compose) is configured but no command-less service is modelled in `atlas.yaml`, Atlas cannot tell who needs it, so `docker compose up -d` still runs (old behavior).
- Services outside the selection are shown in the sidebar as `⊘ … off` (state `disabled`), are **not started at boot**, and can be started by hand from the service menu (`m`), the command palette or MCP `atlas_start_service` (a manual start does not wait for `depends_on`, like [`autostart: false`](configuration.md#services)). Once started they are part of the run like any other service.
- Validation happens before anything starts (exit `1`, nothing touched): an unknown service or profile name fails with `unknown service 'wev' (did you mean 'web'?); available: …`; `--no-deps` without a `SERVICE`/`--profile` is an error. A profile that lists an unknown service is a config error (`atlas config check`).
- Works in the TUI, `--headless` and `--ci`. `--ci` only judges the selected services: the others are reported as `"state": "disabled", "off": true` and never fail the run.
- `--status`, the status file and MCP `atlas_status` mark them: `STATE` shows `off`, the status file has `"deselected": true`, MCP rows have `"off": true`. `atlas_wait_ready` without a service ignores `disabled` services, so it waits only for the selection.

### `--status`

```text
$ atlas dev --status
atlas dev running (pid 4242, updated 1s ago)
mode: runner · 1 attached
SERVICE              STATE     PORT   HEALTH
api                  running   3001   http://localhost:3001/health
web                  starting  3002   -
worker               off       -      -
tunnel               running   54320  prod-db -> localhost:5432
```

`mode:` says who owns the run: `runner` (`--detach` or `--headless`; shows how many TUI clients are attached) or `tui` (a terminal TUI owns it and cannot be attached to). `off` marks a service left out of this run by `SERVICE…` / `--profile` (see [Selecting services](#selecting-services)).

The `tunnel` row appears only while an [SSH tunnel](configuration.md#tunnel) exists: `STATE` is its state, `PORT` the local port, then `<ssh_host> -> <remote_host>:<remote_port>`.

| Exit | Meaning |
|---|---|
| `0` | a live `atlas dev` owns this project (status file fresh, pid alive) |
| `3` | not running; prints `atlas dev not running (<reason>)`, e.g. `no status file`, `process 123 is not alive`, `status is stale (last heartbeat 500s ago)` |

A status file is stale after 120 s without a heartbeat (Atlas refreshes it about once a second). State names: `starting`, `running`, `failed`, `stopped`, `disabled`, `suspended`.

### `--ci`

Starts all selected services (everything unless narrowed by `SERVICE…` / `--profile`; infra first, then app services in dependency order), waits at least 10 s and until nothing is `starting`, no dependency gate or restart is pending, and app services have been started, or `--timeout` expires. Then prints:

```json
{
  "ok": true,
  "services": [
    { "name": "database", "state": "running", "port": 5432 },
    { "name": "migrate",  "state": "stopped", "port": null, "completed": true },
    { "name": "api",      "state": "running", "port": 3001 },
    { "name": "web",      "state": "failed",  "port": 3002, "reason": "dependency api failed" }
  ]
}
```

`ok` is `true` when every service is `running`, `stopped` or `disabled`. Services left out by `SERVICE…` / `--profile` appear as `{ "name": "worker", "state": "disabled", "port": null, "off": true }` and never affect `ok`. A service that exits non-zero, gave up restarting, or whose dependency failed is `failed` (with `reason`) and makes `ok` false. A `oneshot` that exited `0` is `stopped` with `"completed": true` and counts as OK. Progress goes to stderr.

| Exit | Meaning |
|---|---|
| `0` | `ok: true` |
| `1` | `ok: false`, config error, or another atlas already owns the project |
| `130` | interrupted by Ctrl-C / SIGTERM / SIGHUP (services are stopped first) |

`--ci` does not serve the control socket. Both `--ci` and `--headless` run `pre_command` before starting services (see [pre_command](configuration.md#pre_command)).

`ATLAS_CI_MIN_WAIT_SECS=<n>` replaces the 10 s minimum wait (a number of seconds; anything else keeps 10). Atlas's own test suites set it low for services that never die; a pipeline that wants to catch a service dying right after it starts should leave it alone.

### One instance per project

`--ci`, `--headless` and `--detach` take the same singleton lock as the TUI. If another `atlas dev` already runs for that directory `--ci` and `--headless` print `` `atlas dev` is already running (pid N). Check it with `atlas dev --status`. `` and exit `1`, without touching any process. The plain TUI **attaches** to a runner, and only when the lock holder is another TUI (which cannot be attached to) does it ask `Kill it and restart? [y/N]`; see [Runtime › Singleton](runtime.md#singleton-and-the-control-socket).

### Update prompt (`atlas dev`)

Before the TUI takes the terminal, plain `atlas dev` offers a pending update:

```text
╭──────────────────────────────────────────────────────────────────────╮
│ ⬆ Atlas update available: v0.4.1 → v0.5.0                            │
│ Changelog: https://github.com/codeatlasdev/atlas/releases/tag/v0.5.0 │
╰──────────────────────────────────────────────────────────────────────╯
Update now? [Y/n]
```

- The newest version comes from the cache (`~/.atlas/.update_check`) when it is younger than 6 hours; otherwise Atlas checks live with a hard **2 s** timeout and silently falls back to the cache on timeout or error. It never delays startup longer than that.
- **Enter / `y`** runs the same logic as [`atlas update`](#atlas-update), then re-executes the new binary with the exact same arguments, so `atlas dev …` continues on the new version. If the update fails, the error is printed and Atlas asks `Continue with v<current>? [Y/n]`.
- **`n`** continues with the current version and silences that version for **24 hours** (stored in the cache; older caches without the field still load).
- Never asked for `--status`, `--ci`, `--headless`, `--detach` or the runner, when stdin/stdout is not a terminal, or when `ATLAS_NO_UPDATE_PROMPT=1`. On a linked or debug build (`atlas link`) Atlas only prints a one-line hint and never replaces the binary.

### `atlas dev stop`

```text
atlas dev stop [-d, --dir <DIR>]
```

Stops the atlas that owns the project: asks it over the control socket to stop every service and exit (the same graceful path as Ctrl-C: whole task trees, no `docker compose down`, tunnel exit policy applied), then waits up to **15 s** for it to be gone. Works on a background runner, a `--headless` run and a terminal TUI.

| Output | Exit |
|---|---|
| `atlas stopped (pid N)` | `0` |
| `atlas is not running` | `0` (nothing to do) |
| `atlas (pid N) is still stopping after 15s; check: atlas dev --status` | `1` |

### `atlas dev url`

```text
atlas dev url <service> [--json] [--running] [-d, --dir <DIR>]
```

Prints where a service answers, and nothing else, so scripts can use it: `open $(atlas dev url web)`, `curl "$(atlas dev url api)/health"`. While `atlas dev` serves the project through the [local proxy](#atlas-dev-proxy) that is the service's name (`http://api.shop.localhost:7980`), else `http://localhost:<port>`. `--json` prints `{service, hostname, url, port, state}` (what the MCP tool [`atlas_url`](mcp.md#atlas_url) returns). Exit codes: `0` printed, `1` the service has no port or (`--running`) is not running, `3` no service has that name (the error lists the real ones).

### `atlas dev share`

```text
atlas dev share <service> [--cloudflare] [--json] [--detach] [--stop] [-d, --dir <DIR>]
```

A public `https://….trycloudflare.com` URL to one running service, for a webhook, a phone off the network or a reviewer ([#882](https://github.com/codeatlasdev/atlas/issues/882)). It runs a [cloudflared](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/) quick tunnel (no account) to the [local proxy](#atlas-dev-proxy) with the service's name as `Host`, so the dev server sees the name it already accepts and nothing restarts. Prints the URL (`--json`: `{service, url, provider, pid}`) and stays open until Ctrl-C, `atlas dev share <service> --stop`, or `atlas dev` no longer serving the service. `--cloudflare` names the provider (the default and only one today). `--detach` keeps it in the background (output in `.logs/share-<service>.log`) and returns once the URL is known. A service already shared prints its open share. Open shares are in `.logs/.shares.json` and under `shares` in [`atlas_status`](mcp.md#atlas_status). Fails when `atlas dev` does not serve the service through the proxy, or `cloudflared` is not installed; the error says what to run. Agents use [`atlas_share`](mcp.md#atlas_share), denied unless [`agents: { share: allow }`](configuration.md#agents).

### `atlas dev proxy`

```text
atlas dev proxy start [--lan] [--json]
atlas dev proxy status [--json]
atlas dev proxy stop
atlas dev proxy alias <NAME> <PORT> [--json]
atlas dev proxy alias <NAME> --remove
atlas dev proxy trust [--print] [--json]
```

The guide is [Local URLs](local-urls.md). One reverse proxy per machine serves every running service at its [hostname](configuration.md#hostnames): `http://api.shop.localhost` instead of `http://localhost:20001`. `atlas dev` starts it on its own when the project has a service with a `port`, publishes the project's names, and takes them back when it stops; a runner that dies loses its names with its process. With no run using it for a minute the proxy exits on its own (`ATLAS_PROXY_IDLE_SECS` changes the wait), and the next run starts it again. Browsers resolve every `*.localhost` name to this machine, so nothing is written to `/etc/hosts`.

- It listens on loopback only (`127.0.0.1` and `::1`) unless started with `--lan` (below): port 80 when the system lets a normal user bind it on loopback (Linux with `net.ipv4.ip_unprivileged_port_start` lowered; macOS allows it only on every interface, which the proxy does only with `--lan`), else 7980, and the URLs carry that port (`http://api.shop.localhost:7980`). `ATLAS_PROXY_PORT` picks the port. It never asks for `sudo`.
- `status` lists every name it serves (`--json`: `routes: [{hostname, url, service, root, port, on_request, lan_url, alias}]`, `on_request` for a service the first request starts); `http://atlas.localhost` shows the same list in a browser (`Accept: application/json` gets JSON).
- Every response the proxy writes itself is JSON with `x-atlas-proxy: 1`, a stable `error` (`not_found`, `bad_gateway`, `gateway_timeout`, `loop_detected`, `misdirected_request`, `ambiguous_name`), the host and the next step, so an agent tells "the proxy could not reach api" apart from an answer of api. A browser's page load (`text/html` in `Accept`) gets the same JSON as a readable page instead, with the served names as links on a `404`; programs keep the JSON. WebSocket upgrades (HMR) go through.
- `proxy: false` in `atlas.yaml`, or `ATLAS_PROXY=0` for one run, keeps a project on plain ports.
- A request is always answered, whatever the service does. Getting connected takes at most 30 s, a start included. A service that has taken the request then has 10 minutes to begin its answer, long enough for a cold compile, a debugger breakpoint or a long export, before the request gets a `504 gateway_timeout` with the same facts as the `502` (the time your own upload takes is not counted). Only the start of the answer is timed: a response that streams, server-sent events and WebSockets stay open.
- The proxy uses what the run knows. A request made while the service is `starting` (a restart, a hot reload) waits for it, up to 30 s, instead of failing, so a page refreshed mid-restart just loads. When a service does not answer, the `502` carries its `state`, `exit_code`, the last 20 lines of its log (`last_lines`) and the step that fixes it (`next`: read the logs and restart a crashed service, start a stopped one, wait for a starting one).
- A service with [`autostart: on_request`](configuration.md#services) is started by the first request to its name: the proxy asks the run once (a start is a restart, so the other requests of the page load wait for the same start) and the request gets the answer once the service listens. Only a service the run has not started (`stopped`) is started this way; one that someone stopped (`disabled`) or that crashed (`failed`) answers the `502` above. When the run cannot be asked, the `502` says why at once.
- Every request it forwards is one line in the checkout's `.logs/proxy-<service>.log` (`HH:MM:SS [proxy] GET /orders 500 12ms`; the path without its query string, which often carries a token; one previous generation past 2 MB). Read it with `atlas_logs service=proxy:<service>`, or merged with the service's output.
- `alias` gives a backend outside any project a name on this machine: `atlas dev proxy alias storybook 6006` serves `http://storybook.localhost` and prints that URL (starting the proxy if needed); `--json` prints `{name, hostname, url, port}`. Running it again with another port moves it; `--remove` takes it back. An alias stays until removed (no run owns it, so the proxy keeps running while one exists), `status` marks it `(alias)` (`alias: true` in `--json`), and a name a running project serves is refused. For a backend that belongs to a project, use [`routes:`](configuration.md#routes) instead.
- **HTTPS.** The proxy also answers https, on 443 when the system lets a normal user bind it on loopback, else 7943 (`ATLAS_PROXY_TLS_PORT` picks it, `ATLAS_PROXY_TLS=0` turns https off). Certificates come from a local CA it makes on first use (`~/.atlas/proxy/ca.pem`, key `ca-key.pem` readable by you only), name-constrained to `localhost` so it can sign nothing else, one certificate per name issued on the first request. HTTP/2 is offered; WebSockets (HMR) go over HTTP/1.1.
- `trust` makes this system trust that CA, the one step that needs you: macOS adds it to the System keychain (`sudo security add-trusted-cert`), Linux to the system bundle (`update-ca-certificates` or `update-ca-trust`) and to the browsers' NSS database when there is one, Windows to your user's root store (it asks to confirm). Until then URLs stay `http://`; afterwards `atlas dev url`, `atlas_status` and `${api.url}` give `https://…`, and a browser's page load over http is redirected to https (programs without `Upgrade-Insecure-Requests` keep their http answer). `--print` shows the commands and runs nothing. Run without a terminal (an agent), it changes nothing, prints `{"needs": "trust", "command": "atlas dev proxy trust", …}` and exits `2`. Services get `NODE_EXTRA_CA_CERTS` pointing at the CA, so a Node or Bun server can call an https Atlas URL (a value you set wins); other runtimes need the CA added to their own trust.
- **Devices on the network** ([#882](https://github.com/codeatlasdev/atlas/issues/882)). `atlas dev proxy start --lan` restarts the proxy to listen for http on every interface and announces each served name over mDNS as one `.local` label, `web.shop.localhost` → `http://web-shop.local` (plus the port when it is not 80), so a phone on the same Wi-Fi opens it with no IP or port to type. The dev server still gets its `.localhost` name as `Host` (the `.local` one is in `X-Forwarded-Host`), so a host allowlist that admits `.localhost` (Vite's default) admits these requests too. Names are announced while a run serves them and withdrawn within a second when it stops; `atlas dev proxy stop` (or the proxy's idle exit) ends the LAN mode, and the next proxy `atlas dev` starts is loopback-only again. https stays on loopback (a phone does not trust the local CA), so `.local` names are never redirected to https. `status` lists each name's `lan_url` (`--json`: `lan` is the announced address, `routes[].lan_url`). The announcer is `dns-sd` on macOS and `avahi-publish` on Linux (`ATLAS_MDNS_BIN` replaces it); Windows announces nothing, so devices use the address. `ATLAS_PROXY_LAN_ADDRESS` picks the address on a machine with several networks. Two hostnames that differ only in punctuation (`web-shop.x`, `web.shop-x`) flatten to the same `.local` name: it is not announced, and a request for it gets `409 ambiguous_name` naming both. Anyone on the network can reach every served name while `--lan` is on: use it on networks you trust.
- A dev server that proxies to another service by name sets `changeOrigin: true` (Vite, webpack-dev-server); otherwise the request comes back to itself and gets `508 loop_detected`.

## `atlas deploy`

Build locally, upload, and let a driver on the host do lock → swap → health gate → rollback. Subcommands: `rollback`, `status`, `logs`, `history`. Exit codes 0/1/2/3/4. Full reference: [deploy.md](deploy.md).

## `atlas app`

`atlas app` alone opens Atlas Desktop.

```text
atlas app                          # open Atlas.app; first run installs the release matching this CLI
atlas app --install [--latest]     # (re)install: this CLI's version, or the newest release
atlas app --from <PATH> [--no-open]  # install a local Atlas.app or Atlas-*.app.tar.gz
atlas app --status                 # installed path, version, linked or not
atlas app --dev                    # inside the atlas repo: bun run desktop:dev (hot reload)
atlas app [-y|--yes] [--appimage]  # Linux: install the distro package without asking / the AppImage instead
```

Installs into `/Applications/Atlas.app` (or `~/Applications` when `/Applications` is not writable). Downloads `Atlas-<version>-<platform>.app.tar.gz` and its `.sha256` from the public GitHub release (with `curl`, no login) and verifies the checksum. The new bundle is copied next to the old one and swapped in only once complete, so a failed download never breaks the installed app. Refuses while the app is linked (`atlas link --desktop`). Full guide: [Desktop app](desktop.md).

On Linux, a distro that has a release package (Arch, Debian, Ubuntu, Fedora, RHEL, openSUSE; read from `/etc/os-release`, x86_64 only) gets that package instead of the AppImage: `atlas app` downloads it, verifies its checksum, shows the root command and asks `[Y/n]` (`sudo` in a terminal, `pkexec` without one), then opens `/usr/bin/atlas-desktop`. `--yes` / `-y` skips the question; `--appimage` installs the AppImage anyway. When nobody can confirm (no terminal, no `--yes`), the answer is no or the package manager fails, the AppImage is installed as before. Details: [Installation › Install Atlas Desktop](installation.md#install-atlas-desktop).

#### `atlas app --agent`

```text
atlas app --agent [--name NAME] [--scratch]   # start an isolated instance, print its ATLAS_DEBUG_SOCK
atlas app --agent --stop [--name NAME]        # stop one instance, or all
atlas app --agent --restart --name NAME       # quit its app and start it again
```

Debug builds only (inside the atlas repo or from `target/debug/atlas`). The instance has its own `HOME`, hostd dir and debug socket under `/tmp/atlas-agent-<name>/`, no Dock icon or tray, never takes focus and has its window outside every display, so it never appears on your desktop. `--restart` quits the app as the user's Quit does and starts it again with the same `HOME`, hostd and environment, so terminals keep running and the next run restores the workspace; it prints the same ready line. Use it instead of quitting by hand, which leaves the instance's directory to be reclaimed. `--scratch` seeds its `HOME` with your display settings only (theme, terminal, dock, sounds), never servers, hosts, projects or tokens. The instance does not ssh to any machine you did not name in `ATLAS_AGENT_SSH_ALLOW`, and `--stop` keeps the logs of the last 5 instances in `/tmp/atlas-agent.logs/`. `bun run desktop:agent` wraps it and builds the bundle when missing. Details: [Desktop app](desktop.md#agent-instances-bun-run-desktopagent).

#### `atlas app debug`

```text
atlas app debug info | state | a11y [SELECTOR] | perf [--seconds N]
atlas app debug logs [--level log|info|warn|error|debug|csp] [--since SEQ]
atlas app debug eval <JS>
atlas app debug shot [PATH] [--selector CSS | --rect x,y,w,h | --full | --window]
atlas app debug record PATH (--seconds N | --until SELECTOR) [--fps 24|30|60]
atlas app debug wait TARGET [--expr] [--timeout MS]
atlas app debug click SELECTOR | type SELECTOR TEXT [--delay MS]
```

Drives a running **debug** build through `$ATLAS_DEBUG_SOCK` (default `~/.atlas/desktop-debug.sock`, which is YOUR app: agents use `atlas app --agent` and its socket instead) without touching the mouse or keyboard. `eval` takes an expression or a body with `return` and awaits promises. `shot` is a page snapshot (retina, no permission); `--window` is the compositor's picture of the whole window. `click`/`type` are DOM events in the webview, never OS input. Release builds do not contain the bridge.

### `atlas app browser`

```text
atlas app browser goto <url> [--tab T] [--worktree W] | snapshot | click @eN | fill @eN <text> | screenshot   [--json]
```

The embedded browser. `snapshot` lists visible interactive elements with refs (`@e1`…); refs are valid until the next snapshot.

### `atlas app open` and `diff`

```text
atlas app open <path> [--worktree W]
atlas app diff [--worktree W]
```

## `atlas folder`

The folders a person keeps a project's chats and crewmates in (see [Folders](desktop.md#folders)). The project is the one of the current directory; `--project DIR` names another. `--json` prints one document with `ok`, and on a refusal `code` and `message`. Exit 0 done, 1 refused.

```sh
atlas folder list
atlas folder create "Release" [--color blue] [--icon rocket]
atlas folder rename Release "Next release"
atlas folder move chat:<conversation> --to Release     # without --to: back to the list
atlas folder delete Release                            # what was in it goes back to the list
atlas folder pin chat:<conversation>                   # shown first, also while closed (unpin takes it back)
```

## `atlas machine`

```text
atlas machine status [--json]
atlas machine why [--json]
atlas machine sessions [--json] [--suspend-idle]
atlas machine incidents [--json]
atlas machine ls [--json]
atlas machine add <user@host | code> [--json]
atlas machine share [--json]
atlas machine rename <computer> <name> [--json]
atlas machine remove <computer> [--json]
```

Why is the computer slow? All work without `atlas dev`.

- `status`: cores, load, free memory, disk and the heavy-job queue, under one sentence saying what is short: memory (the OS reports pressure, or under 10% is free) or processor (load above the number of cores). The heavy queue starts waiting earlier than that.
- `sessions`: what the terminal host keeps running (`running_list`), heaviest first: each terminal and chat engine with its project, state, memory and CPU of all it started, and age. `--suspend-idle` ends the engines of chats at rest (`chat_suspend`); each resumes its session with the next message. End one with `atlas term kill <id>` or `atlas chat stop <conversation>`. It starts no host.
- `why`: CPU and memory grouped by **owner**: agent session, project and what it runs (agent, tests, build, dev server, browser). An owner is what Atlas recorded for the processes it started (terminals, services, agent instances), also after they detach from their parent. Atlas itself (the app, its background processes and its web views) is listed as `Atlas`. Everything else is listed as `outside Atlas`, by app (web views and other helpers count for the app they work for), so the groups add up to the whole machine; the lighter apps are summed as `other`. A coding agent started outside Atlas is one row per process tree (with its pid and what it opened), named by the project of its working directory. An owner or project read from a command line, not from a record, is marked `suspected`.

- `why` also lists **tests and builds running without a slot** of the heavy queue (`outside_queue[]` in `--json`): cargo, `bun test`, vitest, jest, pytest, playwright, tsc, svelte-check, vite and astro builds, go, flutter, gradle and xcodebuild, the topmost process of each with what it started. Each row has the project, how long it runs, its CPU and memory, the command through the queue and the action line for that project's `atlas.yaml`. What a job holding a slot started is not outside, nor is what a language server runs.

- `incidents`: the last times the computer ran out of memory, newest first. On macOS it reads the system's `JetsamEvent` reports (the programs holding memory at that moment, and how many processes were ended); on Linux, the kernel's OOM kills from the journal. Neither report names a command or a session, so `atlas hostd` keeps a flight recorder: while a session is alive it notes the heaviest owners (session, project, program names, CPU and memory; never a command line or an environment) every 30 s, every 10 s under pressure, keeping 30 minutes in `~/.atlas/machine/`. When the pressure turns critical or the system writes a new out-of-memory report, the window before that moment is kept (the last 5 incidents) and `incidents` shows who held the memory. Windows writes no report there, so only the pressure starts one.

`--json` has stable keys (`pressure` is `ok`, `warn` or `critical` as the OS says it, `swap_used_bytes` is `null` on Windows) and `why --json` is what the MCP tool [`atlas_machine_why`](mcp.md#atlas_machine_why) returns.

### Your computers

Several computers of yours work as one. A computer is its Atlas host: an id and a name, reached directly (encrypted, through NAT) or over SSH.

- `add <user@host>`: puts Atlas there if it is missing (the release of this version, checked against its checksum), lets this computer in and keeps both routes. `add <code>` takes what `share` shows on the other computer: ten characters like `K7QF2-M9XTP` (case and dash ignored), or the long link.
- `share`: shows a one-use code, valid for 10 minutes, and asks you to say yes to the computer that uses it. It gives full access to this computer, so only a person in a terminal can run it: an agent is refused.
- `ls`: your computers, whether each is reachable, and who can use this one. `rename` names one. `remove` forgets it and takes its access away, cutting its connections at once.
- The short code finds the computer by itself. A key pair is derived from it and the hour (argon2id), and a record under that key on the public lookup relay holds the computer's addresses, encrypted with a second key from the code. The record never holds the code or the computer's id in clear, and is taken back when the code is used or replaced. `atlas crew pair`, `atlas crew invite` and the phone's pairing show one too (`mobile_pair_start` returns it as `short_code`). With no internet, or `ATLAS_MOBILE_RELAY=0`, there is no short code and the link is what you paste.
- `atlas term ls|read|send|wait --on <computer>` and `atlas chat list|send|export --on <computer>` run on another computer (`chat ls` and `chat read` are the same words). A computer that is unknown or does not answer is an error: nothing runs here instead.

`--json` has stable keys (`pressure` is `ok`, `warn` or `critical` as the OS says it, `swap_used_bytes` is `null` on Windows) and `why --json` is what the MCP tool [`atlas_machine_why`](mcp.md#atlas_machine_why) returns.

### `atlas machine queue`

The machine-wide queue that [`atlas work run --heavy`](#atlas-work-run---heavy) puts jobs in. `atlas machine queue status [--json]` shows who runs, who waits and for how long; `atlas machine queue wait <id> --timeout S [--json]` waits for a detached job (exit `75` while it is still queued or running); `atlas machine queue check [--json] -- <cmd…>` says whether a command belongs in the queue.

### Task cache (`atlas work run --cache`, `atlas machine cache`)

```text
atlas work run --cache [--input <GLOB>]... [--output <PATH>]... [--env <NAME>]... [--tool <PROG>]... [--cache-failures] [--heavy] [--label <NAME>] -- <cmd...>
atlas machine cache status [--json]
atlas machine cache gc
atlas machine cache clear
```

Run a command through the **machine-wide task cache** so identical work never runs twice, whichever worktree or agent asks. The key is a sha256 of the argv, the **bytes of every input file as they are on disk now** (uncommitted edits included, `.gitignore` respected), the values of the declared `--env` names and the `--version` of the declared `--tool`s. The folder the command runs in is not part of the key: two worktrees with the same bytes share one result, two with different edits never do.

- **Hit:** the stored outputs are put back (copy-on-write clone where the file system can, a copy otherwise; a declared folder is emptied first), the log is replayed to the same stdout/stderr, a line `atlas machine cache: hit <key> (…)` goes to stderr and the exit code is `0`. Nothing runs; a small entry takes a few milliseconds.
- **Miss:** the command runs (with `--heavy`, behind the [heavy queue](#atlas-work-run---heavy)), its output passes through live, and **only an exit code of 0 is stored** (`--cache-failures` also stores a failure, and a hit replays its exit code). A failing run is still reported to `atlas_last_result`.
- **Inputs:** `--input` globs (repeatable) pick the files that count; with none, every file under the current folder that git would not ignore does. **Outputs:** `--output` paths (files or folders inside the current folder, no `..`) are what a hit restores; without any, only the log and the exit code are cached. A bad output path or a `--tool` that cannot print its version stops the run before the command starts.
- **Store:** `~/.atlas/cache/` (`ATLAS_CACHE_DIR` moves it). Contents are blobs by sha256 (outputs and logs, stored once however many entries and worktrees share them) and entries by key. The size cap is `ATLAS_CACHE_MAX_BYTES`, else `cache.max_bytes` in `~/.atlas/config.json` (`{"cache": {"max_bytes": 4294967296}}`), else 2 GiB: the least recently used entries are evicted so the store never ends a write above it, and an entry larger than the cap alone is not stored. Writes are atomic and one lock serialises mutations, so two agents caching the same key at once leave one valid entry. A log is kept up to its newest 8 MiB.
- `atlas machine cache status` shows the entries, size against the cap and the counters (hits, misses, time saved: the original duration, once per hit; total and per project; `--json` is `stats.json`'s shape, which Atlas Desktop reads; it includes `days`, the hits and time saved per UTC day for the last 30 days, which is what "saved in the last 7 days" is read from). `atlas machine cache gc` drops blobs no entry uses and trims to the cap; `atlas machine cache clear` empties everything.
- In `atlas.yaml`, an [action](configuration.md#actions) with a `cache:` block (`inputs`, `outputs`, `env`, `tools`) runs through `atlas work run --cache`. The MCP tool [`atlas_last_result`](mcp.md#atlas_last_result) answers what a task last did: exit, duration, when, log tail, hit or miss.

## `atlas doctor`

```text
atlas doctor [--json]
atlas doctor --data [--dry-run | --fix] [--json]
atlas doctor --hygiene [--dry-run | --fix] [--json]
atlas doctor --bundle [--json]
```

Plain `atlas doctor` checks the install, each with the one command that fixes it, and exits 1 when something is broken:

- **new terminal**: starts your account's shell the way a terminal does (Linux: interactive, not login; macOS: login) and asks which `atlas` it runs. On Windows a new terminal takes its `PATH` from the registry, not from a shell, so doctor reads the system `Path` (`HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`) and your user `Path` (`HKCU\Environment`), expands `%USERPROFILE%`-style references, and looks for `atlas.exe` along them in that order (with the `PATHEXT` extensions). Fails when there is none (re-run the installer), warns when another `atlas` comes first on `PATH` or the shell does not answer in 6 s (on Windows: when the registry cannot be read).
- **this terminal**: whether `~/.atlas/bin` is on this shell's `PATH` (prints the `export` line).
- **desktop app**: installed, and on the CLI's version (`atlas update`); missing with a graphical session suggests `atlas app`.
- **terminal host**: whether hostd answers (it starts on demand, so only a warning).
- **local https**: whether this system trusts the [local proxy](#atlas-dev-proxy)'s CA; until it does, service URLs are http and the fix is `atlas dev proxy trust` (a warning; `ATLAS_PROXY_TLS=0` reports https as off).

`--data` checks the two files Atlas Desktop keeps your projects and workspace in (`~/.atlas/desktop/projects.json` and `workspace.json`) with the same rules the app loads them by. It says what is wrong (a repeated project, a tab outside every pane, a file that is not valid JSON), and **changes nothing** unless you add `--fix`. `--fix` repairs the file, or moves an unreadable one aside, and prints where the old content is (`<file>.repaired-<time>` or `<file>.corrupt-<time>`, beside it; every repair is also a line in `state.log`). A file written by a newer Atlas is never changed. An Atlas from before these checks still overwrites the whole file, so while one runs beside a newer one on the same home it can erase tabs the newer one saved: quit it. Exit 0 when nothing is left to do, 1 otherwise. `--json` prints `{files: [{file, path, status, fixes: [{code, id}], error, copy, copies}]}`, where `status` is `ok`, `missing`, `repairable`, `repaired`, `unreadable`, `set_aside`, `newer` or `error`.

`--hygiene` looks instead at what Atlas and the agents it runs left behind, and the disk it owns. **Look-only by default** (`--dry-run`); `--fix` changes things.

It lists:

- **Orphaned processes**: processes of a session whose owner (terminal, `atlas dev`, hostd) is gone, with pid, name, what started them and the project, plus how many processes of live sessions it left alone. They are found by the `ATLAS_SESSION` tag on Linux and by what the owner recorded under its roots on macOS and Windows, which cannot read another process's environment; on those a process that forked and detached within about 2 s of starting was never seen and is not listed ([sessions and hygiene](runtime.md#sessions-and-hygiene));
- **Disk per project** (the folders in Atlas Desktop): `target/`, `node_modules`, `.logs` and `.atlas/worktrees/*`;
- **Atlas temp and cache dirs** against their caps;
- **On macOS, heavy dirs Spotlight indexes** (`target/` and `node_modules` of a project or its worktrees with no `.metadata_never_index` in them or above).

`--fix` ends the orphans (SIGTERM, 3 s, SIGKILL, exact pids, a recycled pid never), deletes registered dirs of dead sessions and trims the others to their caps, drops rotated `*.prev.log` when a project's `.logs` is over 200 MiB (the live `<service>.log` stays), and adds the `.metadata_never_index` marker to the indexed heavy dirs (a marker file only). On macOS it also removes the Launch Services registrations of an `Atlas.app` that is no longer on disk (no other app's); without `--fix` they are listed (`staleApps` and `unregistered` in `--json`). **`target/`, `node_modules`, worktrees and any file Atlas did not create are never removed**: they are reported so you decide.

| Output | Exit |
|---|---|
| the report (and, with `--fix`, what was ended, freed and marked) | `0` |
| `--fix` left a process running after SIGKILL | `1` |

`--json` prints `{"report": …, "fixed": …|null}`, the same value the desktop panel and the MCP tool `atlas_hygiene` read.

**Toolchain caches.** `atlas doctor --hygiene` also lists the machine's Go build cache, cargo registry, npm, uv, pip, Gradle, Xcode DerivedData and Docker build cache: size, what was not used for 14 days (2 when the disk is under 10% free; never anything used in the last 24 hours), and the program using it now, which keeps all of that cache. Nothing is removed, `--fix` included, and bun's install cache is never listed. `age_by` says what an age counts: `use` (Go anywhere, everything on Linux) or `write` (the rest on macOS and Windows, where reads leave no trace, so a file read yesterday can look old). It also names scheduled jobs (LaunchAgent, systemd timer, crontab) that delete the same caches. `--json` has `caches` and `cleaners` (`null` on Windows, where jobs are not read).

### `atlas doctor --bundle`

Prints the diagnostics bundle for a bug report, for when the app does not open at all. It is the report behind **Copy details** in Atlas Desktop: both call one probe (`atlas_host::bundle`) and a test keeps the two texts line for line the same; only the head differs (`Where: atlas doctor --bundle`). Everything is best effort and bounded, so a missing tool or a dead hostd is a line in the report, never a failure. It does not combine with `--hygiene`.

- **Versions**: the CLI, and the terminal host (`not running` when hostd is not running or does not answer its `info` call within 2 s; the bundle never starts it). The app's own version is not known from here, so `--json` leaves `versions.app` empty.
- **Machine**: distro (`/etc/os-release`), kernel, session (`XDG_SESSION_TYPE`, `XDG_CURRENT_DESKTOP`, and the compositor when its socket variable says which), one line per GPU with its driver (`/sys/class/drm`), the NVIDIA module version (`/proc/driver/nvidia/version`), the Mesa, GTK and WebKitGTK versions (`pkg-config`, else `pacman`, `dpkg` or `rpm`, each query bounded to 1.5 s) and the `WEBKIT_`, `GDK_`, `GSK_`, `LIBGL_`, `MESA_`, `LIBVA_`, `__NV_` and `__GLX_` variables you set. The CLI asks the system packages, so it cannot name the WebKitGTK or GTK an AppImage bundles; **Copy details** in the app can.
- **How Atlas was installed**: `$APPIMAGE`, the binary that ran and the package manager that owns it (`pacman`, `apt`, `dnf`, `zypper`), and whether `atlas` and `atlas-desktop` are in `~/.local/bin`.
- **Crashes**: core dumps of the last 24 hours for `atlas*` and `WebKit*` executables (`coredumpctl list`, bounded to 3 s: time, signal, pid and executable, never the core; `unavailable` when the tool is missing, fails or times out), and Atlas's own crash reports: when the newest happened and how long ago, and its message line (never the backtrace). `--json` carries the newest three.
- **Logs**: the last 40 lines (of the last 1 MiB) of `~/.atlas/desktop/app.log`, `~/.atlas/desktop/stderr.log` and `~/.atlas/hostd.log`, identical repeated lines collapsed to `(repeated N×)`; a log that is missing or empty is left out.

Tokens are redacted and your home directory is written as `~`. On macOS the OS line carries the version from `sw_vers` and the bundle adds the kernel and the WebKit version; on Windows it adds the build and the WebView2 runtime version. What an OS cannot tell is left out (core dumps are asked of `systemd-coredump` on Linux only).

| Output | Exit |
|---|---|
| the bundle as text, or with `--json` the same payload the app builds (camelCase) | `0` |


## `atlas init`

```text
atlas init [--dry-run] [--json] [-d, --dir <DIR>]      # default .
```

Writes a minimal `atlas.yaml` (`name:` from the directory plus detected services, or a commented example) and prints what it detected. Fails if `atlas.yaml` already exists. This is also how you **save** what `atlas dev` [detected](configuration.md#no-atlasyaml-detected-config) in a folder without one: the file is exactly the config that run used. The file starts with the [schema line](configuration.md#json-schema-editor-autocomplete). `--dry-run` prints the file instead of writing it (also when one exists, to compare); `--json` prints `{file, written, yaml, detection}`, where each detected service carries its `dir`, `port` (`null` = `port: auto`), wired `env` and the `reason` it was picked (`apps/web/package.json script dev (vite)`).

## `atlas clone`

```bash
atlas clone acme/shop                                  # owner/repo of GitHub, into ./shop
atlas clone git@github.com:acme/shop.git ~/code/shop   # any git URL, into the folder named
atlas clone acme/shop --on studio                      # on another computer of yours (`atlas machine ls`)
atlas clone acme/shop --dry-run --json                 # where it would go and the clones already there
```

Clones with your own git credentials (SSH key, agent or credential helper) and never asks in the terminal; a URL that carries a password or a token is refused. Then it adds the folder to the app's projects. When a clone of the same repository is already there, it says where and does nothing (`--again` clones another). A destination with files in it is never touched. Ctrl-C cancels and removes only what the clone made.

`--json` prints one document: `{"ok":true,"path","url","project"}`, or `{"ok":false,"code","message","next"}` with `code` one of `clone.bad_source`, `clone.secret_in_url`, `clone.exists`, `clone.already_cloned`, `clone.auth`, `clone.host_key`, `clone.not_found`, `clone.network`, `clone.disk`, `clone.denied`, `clone.bad_folder`, `clone.no_git`, `clone.too_old`, `clone.cancelled` or `clone.failed`. Exit 0 done, 1 refused or failed, 130 interrupted.

## `atlas config`

```text
atlas config check [-d, --dir <DIR>]   # default .
atlas config schema
atlas config explain [SERVICE] [--json] [-d, --dir <DIR>]
atlas config migrate [--dry-run] [--json] [-d, --dir <DIR>]
```

- `check` validates `atlas.yaml` plus `atlas.local.yaml`. Prints `OK: <path> is valid` and exits `0`, or prints every error and exits `1`. A missing or unparsable file is an `error:` and exits `1`. Details: [Validation](configuration.md#validation).
- `schema` prints the JSON Schema (draft-07) for `atlas.yaml` to stdout.
- `explain` shows the config a run would use, before anything starts: for each service (or only `SERVICE`) its URL, port, directory, dependencies, probes and environment, each value with the place it came from (`atlas.yaml`, `atlas.local.yaml`, `auto` for a leased port, `env_files`, `atlas` for what Atlas injects, `default`) and, for the two files, its line (`[atlas.yaml:12]`; `--json`: `line`, null when the value is in no file or sits in a flow mapping over several lines), plus the command as written and as it will run (after `${api.url}` references and framework port flags). Env values that look secret show `[redacted]`. `--json` prints what the MCP tool [`atlas_config_explain`](mcp.md#atlas_config_explain) returns. Exit `3` when no service has that name (the error lists the real ones).
- `migrate` rewrites each value in `env:` or `command:` that repeats a service's fixed port (`http://localhost:3001`) into a reference to it (`http://localhost:${api.port}`), in place: comments and layout stay, and an edit is kept only when the file reads back equal once the reference is filled in ([References between services](configuration.md#references-between-services)). `--dry-run` writes nothing; `--json` prints `{file, written, edits: [{line, path, from, to}], skipped: [...]}`. A second run finds nothing to do.

## `atlas agent`

The coding agents live on this computer, and messages between them. Every one has a name, `<worktree>/<engine>` (`feat-cli/claude`, a second one `feat-cli/claude-2`), kept until its session ends and not given to another that day. How a message reaches each engine, and what is known of it, is in [Agents that talk to each other](agents.md#agents-that-talk-to-each-other).

```bash
atlas agent start codex "review the last commit"  # another engine as your helper (`--name`, `--role`, `--model`, `--effort`, `--worktree`)
atlas agent ls                                # who is there, and what each does now (`atlas agent` alone too)
atlas agent send feat-cli/claude "main is red: do not land yet"
atlas agent ask api/omp "which port does the API use?" --wait=300
atlas agent reply <id> "3000"
atlas agent inbox                             # what was written to you; a person sees every message
atlas agent read api/omp                      # what it said last
atlas agent wait <id>                         # or a name: until its turn ends
atlas agent wait api/omp web/codex            # several: until all are ready (`--any`: the first)
atlas agent stop api/omp                      # stop its turn; an agent stops only helpers it started
atlas agent crew off                          # this project's crewmates stop seeing your agents
atlas agent quiet on                          # stop all messages between agents; only a person turns it off
```

`start` makes a chat of that engine whose parent is you: it never has more permission than you, its result is written to you once when it ends (or why it failed), and stopping you stops it. An agent starts at most 8 at a time, three levels deep. A person says for which chat with `--chat <conversation>`; stop one alone with `atlas chat stop <conversation>`.

Who sends is told by the terminal host from the process that calls, never by a flag: a command in your own shell is yours, a command an agent runs is that agent's. An agent cannot write to one that may do more than it without asking, send the same text to the same one twice in 10 minutes, send more than 30 messages an hour to one, or answer more than 5 times in a row with no person in between. A message holds 8 KB and waits 24 hours.

`wait` with several targets answers `targets` (each one's `state` and `done`) and `ready`; when the time runs out it exits 75 with the ones that are ready.

`--json` prints one document with `ok`; a refusal has `code` (`mail.refused`), `reason`, `message` and `next`. Exit 0 done, 1 refused or failed, 2 usage, 75 a wait ran out (`next` says how to go on waiting).

## `atlas channel`

A channel is one conversation of several agents of a project, and of you. See [Agents in channels](agents.md#agents-in-channels).

```bash
atlas channel create "Release" api/omp web/codex   # members by their names in `atlas agent ls`
atlas channel ls
atlas channel read <id>                            # members and what was said (`--since SEQ`)
atlas channel send <id> "@web-codex is it ready?"  # @name wakes that member
atlas channel add <id> docs/claude
atlas channel leave <id>                           # an agent leaves
atlas channel stop <id>                            # a person stops what the members do for it
atlas channel delete <id>                          # a person only
```

An agent sees only the channels it is a member of. `--json`, refusals (`channel.refused` with the `channel.*` code in `reason`, or `mail.refused`) and exit codes are those of [`atlas agent`](#atlas-agent).

## `atlas crew`

```text
atlas crew install <ssh-target> [-y|--yes] [--port <N>] [--identity <KEY>] [--binary <PATH>]
atlas crew update <ssh-target> [--version <X.Y.Z>] [--rollback] [--port <N>] [--binary <PATH>]
atlas crew uninstall <ssh-target> [-y|--yes]
atlas crew export <ssh-target> [-o <FILE>] [--crewmate <ID>]... [--with-secrets]
atlas crew import <ssh-target> <FILE> [--rename]
atlas crew status <ssh-target> [--port <N>] [--identity <KEY>] [--json]
atlas crew capabilities <ssh-target> [--crewmate <ID>] [--json]
atlas crew logs <ssh-target> [-f|--follow]
atlas crew login <ssh-target> <omp|claude|codex|opencode>
atlas crew pair <ssh-target> [--port <N>]
atlas crew task unblock <ssh-target> <crewmate> <task> [--skip] [--json]
atlas crew task notify <ssh-target> <crewmate> <task> [--json]
```

Turn a Linux server (x86_64 or aarch64) with systemd and sudo into a crew server that runs crewmates around the clock, and manage it over SSH. `install` also migrates a server installed under the old `atlas-bot` name and keeps its data and system user; `atlas bot …` is a hidden alias of `atlas crew …`. `--binary` (or `ATLAS_CREW_BINARY` for `install`) uploads a Linux build instead of downloading this version's release. `update` puts this CLI's version (or `--version X`) on the server, keeps the previous binary as `atlas.prev`, waits for hostd and rolls back by itself if it does not answer; `--rollback` restores `atlas.prev`. `status` ends with the server's atlas version and whether it is behind this CLI. `uninstall` lists what it deletes first, offers an export and asks for the server name in a terminal (`--yes` skips the questions, still prints what is gone; no terminal and no `--yes` refuses). `export` writes a versioned `.tar.gz` of the crewmates, memory, task history, automations and usage (secrets only with `--with-secrets`, then the file is 0600; never the `work/` checkout or agent sign-ins); `import` restores it, refusing id collisions unless `--rename`. Full guide: [Atlas Crew](crew.md#back-up-and-move-crewmates).

## `atlas mcp`

```text
atlas mcp [-d, --dir <DIR>]
```

Runs the MCP server over stdio. `--dir` is the project directory; when omitted, Atlas uses the [project root](#atlas-path) of the current directory (nearest `atlas.yaml`, else nearest `.git` or package manifest, else the current directory itself), so the tools also work in a folder without `atlas.yaml` (`atlas_config` then reports the [detected](configuration.md#no-atlasyaml-detected-config) services). stdout carries protocol messages only; a one-line `atlas mcp: serving <dir> on stdio` goes to stderr. Exits when the client closes stdin. Full guide: [MCP](mcp.md).

## `atlas update`

```text
atlas update [--check] [--channel <stable|beta|alpha>] [--json] [--downgrade] [-y, --yes]
atlas update channel [<stable|beta|alpha>] [--json]
# alias: atlas up
```

Looks up the newest release of your [release channel](versioning.md#channels) (with `curl`, no login and no GitHub API calls: the public `releases.atom` feed for every channel: Stable is the newest tag without a prerelease label, never the `releases/latest` redirect alone, which is the newest alpha while Alpha is the default) and, if it is newer than the running version, downloads `atlas-<version>-<platform>.tar.gz` and its `.sha256` from the release, verifies the checksum, replaces the running binary in place (keeping a backup that is restored if the app cannot follow), and then refreshes skills and every agent setup it finds (OMP, Claude Code, Codex, OpenCode), using the new binary (failures are non-fatal). An installed [Atlas Desktop](desktop.md) is brought to the same version (`atlas app --sync`) and the terminal host is reconciled. `--check` only reports. Homebrew installs are told to run `brew upgrade atlas`. Refuses while `atlas link` is active (it would overwrite the dev build); run `atlas unlink` first.

**Network failures.** Every request has a 10 s connect timeout and retries transient errors up to 3 times; a download has no total time limit (the desktop bundle is large) but is aborted when it stays under 1 KB/s for 30 s, and curl resumes it on retry. A failed lookup is an error, never a different answer: if the release feed cannot be read, or the newest beta/alpha build cannot be confirmed as published (only an explicit 404 means "not published yet"), `atlas update` reports the failure instead of offering Stable or an older build, and the cached check result is kept.

**Channels.** `stable`, `beta` and `alpha` (the default while Atlas is in alpha; Stable again once a real Stable exists) describe how far a release has been soaked, not how finished Atlas is; see [Versioning and release channels](versioning.md). The channel is one word in `~/.atlas/update-channel`, shared with Atlas Desktop; with no file (or an unreadable one) you follow the default. An install that never chose a channel therefore sees the newest alpha as an update (never a downgrade). `ATLAS_UPDATE_CHANNEL=<name>` overrides it for one process (scripts, CI); an invalid value is ignored.

- `--channel <name>` **saves** that channel, then updates from it. Without the flag the saved channel is used. An unknown name is an error that lists the valid ones (exit code 2).
- `atlas update channel` lists every channel with its promise, risk, cadence, audience and what it offers *right now* for your install, and marks the one you follow. In a terminal it ends with a numbered picker (`1`-`3` or the name; Enter keeps the current one); piped, it only prints. `atlas update channel <name>` saves the channel and prints what switching means plus what it offers now.
- `--check --json` prints a single object and never installs:

  ```json
  { "installed": "1.3.0", "channel": "beta", "offered": "1.4.0-beta.1", "tag": "v1.4.0-beta.1", "action": "update" }
  ```

  `action` is `update` (a newer build is offered), `downgrade` (only an older build is offered) or `none`; `offered` and `tag` are `null` when the channel has nothing published. `atlas update channel --json` prints `{ "selected", "installed", "channels": [...] }`, one entry per channel with the same copy the command prints plus `selected`, `tag`, `offered` and `action`.

**Withdrawn releases.** A version listed in `data/yanked.json` (how to add one: `docs/release.md`, "Yanking a bad release") is never offered by any channel. When the version *you run* is withdrawn, `atlas update` prints why and what replaces it, `--check --json` carries it as `"yanked": { "version", "reason", "replacement" }` (`null` otherwise), and an older safe release is installed without `--downgrade` (the downgrade confirmation still applies). An unreadable list is logged and ignored.

**Downgrades are never automatic.** When the channel offers something *older* than the build you run (for example you run an alpha and switch to Stable), `atlas update` installs nothing: it says which version you run, which one the channel offers, that you get updates again once the channel passes your build, and how to go back. `atlas update --downgrade` installs that older release anyway, after a data-compatibility warning and a `[y/N]` confirmation (default No; `--yes` skips it, and outside a terminal it is required). The download goes through the same checksum verification, backup and rollback as any update. It is not available for Homebrew or system-package installs (their package manager owns the version).

**Installs another tool owns.** A binary installed by Homebrew, or by a Linux system package, is never overwritten by `atlas update` itself.

- *Homebrew:* `atlas update` prints `brew upgrade atlas` and exits 0 (the desktop app sees `@@atlas managed homebrew` and does not report "up to date").
- *System package (Arch, Debian/Ubuntu, Fedora/openSUSE):* the owner is found with `pacman -Qo`, `dpkg -S` or `rpm -qf` (the `/usr/bin` path rule is the fallback). `atlas update --check` reports current and latest. `atlas update` downloads the matching asset and its `.sha256`, verifies it **before any privilege escalation**, prints the command, confirms (`--yes` skips; required without a terminal) and installs it via `sudo` (`pkexec` without a terminal; `sudo` is never run without one), holding `~/.atlas/.update.lock`. Then it refreshes skills and agent setups with the installed binary. See [Linux packages](installation.md#linux-packages). If no package manager is found, it prints where to get the package and emits `@@atlas managed package`. Without a terminal and without `--yes` (the app's Update), or without `pkexec`, it downloads nothing: it prints the package manager's command and emits `@@atlas managed package <manager> <install|manual> <command…>` (exit 0 under the app, an error naming the command otherwise); the app shows the command with a Copy button and, for `install`, an "Install now" that runs `atlas update --yes`.
- `--check --json` adds `"managed": true`, `"manager"` (`pacman`, `apt`, `dnf`, `zypper` or `null`) and `"command"` (the exact line, only when an upgrade is offered), and `action` is `package` (Linux package) or `managed` (Homebrew) instead of `update` when an upgrade is offered; `none` and `downgrade` stay as they are.

**What it refuses.** A debug build or a binary reached through an `atlas link` symlink is never replaced (the same rule `atlas dev` uses before it offers an update; `atlas unlink` goes back to the release build). Before downloading, it checks that the CLI's directory and the installed app can be written and names the artifact that cannot, so it never replaces the CLI and then rolls it back because the app is read-only. Skills and agent hooks are refreshed only after the app followed; when the app cannot, the CLI is rolled back and the previous binary refreshes them, so they are never newer than the CLI that stays.

**Cache.** The daily-notice cache `~/.atlas/.update_check` is written atomically (a `.tmp` file and a rename); an unreadable file keeps its "not now" dismissal; and a failed check (offline) is stamped, so nothing retries for 30 minutes (an offline `atlas dev` start no longer waits for the network). Every live check leaves its answer there, `atlas update --check` and `--check --json` included (an offer, or "nothing newer"): that is how a phone's **Check now** refreshes what hostd shows as the computer's version line ([Atlas Mobile](mobile.md#update-atlas-from-the-phone)). The exit banner prints the package manager's command for package installs.

## `atlas term`

```text
atlas term ls | read <pty> [--lines N] | send <pty> <text> [--enter] | kill <pty> [--force] | wait <pty> --for exit|idle [--timeout S]   [--json]
atlas term run [--stdin] [--timeout S] -- <command>   [--json]
```

Terminals of Atlas Desktop. With the app open it routes through the app (SSH hosts, agent state: `wait --for idle` returns when an agent's turn ends); otherwise it talks to the local `atlas hostd`. `send --enter` to an agent tab submits the text as a prompt. `wait` exits 2 on timeout.

`kill` refuses, with exit 3, a terminal whose end would lose work (a program in front, an agent at work, its helpers or background commands): `--json` answers `{"code": "term.would_lose", "args": {...}}`, or `term.unknown_loss` when the host cannot tell. `--force` ends it anyway.

`run` has the terminal host start the command, in this folder and with this environment, and leaves with the command's exit code (124 when `--timeout`, 600 s by default, stopped it). It is for a terminal that macOS left in a login it ended: there `git push`, commit signing, SSH and opening a window fail, and through the host they work. Output comes when the command ends.

**From inside an agent**, `send` only types into another agent that is idle or working: it is how one agent gives another a prompt. It refuses, with exit 3 and `{"code": "term.agent_refused", "args": {"pty", "reason"}, "message", "next"}`, the caller's own terminal (`own`), a terminal with no agent in front, which is your shell (`no_agent`), an agent waiting for an approval or an answer (`needs_person`) and a terminal whose state cannot be told (`unknown`). What it types is text: printable characters, newlines, tabs and a final Enter; control keys are refused (`control_keys`). The terminal host checks at every write; there is no `--force`, and a person is not affected. An instance an agent started for its own tests (`atlas app --agent`) takes anything.

## `atlas chat`

```text
atlas chat list [--cwd DIR]
atlas chat sessions [WORD...] [--cwd DIR]... [--limit N]
atlas chat commands <chat>|<engine> [WORD...]
atlas chat open <chat> | --agent claude|codex|omp|opencode|<acp> [--cwd DIR] [--session ID]
atlas chat open <chat> --terminal [--wait | --stop] [--dry-run]
atlas chat send <chat> <text|-> [--client-id ID] [--image FILE]... [--now]
atlas chat tell <chat> <helper> <text|-> [--client-id ID]
atlas chat aside <chat> [QUESTION] [--after ID]
atlas chat follow <chat> [--turn ID] [--since SEQ]
atlas chat queue <chat> [--edit ID TEXT | --move ID PLACE | --remove ID | --resume]
atlas chat stop <chat> [--dry-run]
atlas chat answer <chat> <request> --allow [--always] | --deny | --choose QUESTION=ANSWER... | --cancel
atlas chat models [--cwd DIR] [--refresh] [--wait SECONDS]
atlas chat delete <chat> [--dry-run]
atlas chat switch <chat> [--agent A] [--model M] [--effort E] [--mode P] [--dry-run]
atlas chat export <chat> [--format md|json] [-o FILE] [--debug]
atlas chat trust [DIR] [--agent A] [--digest D]
                                                                          [--json]
```

The chats of your projects' own coding agents, without the app, through `atlas hostd` (running; `atlas hostd --reconcile` when it is older than the command). Nothing asks a question: every command finishes or fails by itself.

### Every conversation, of every engine

`atlas chat sessions` lists what you can go back to on this computer, whatever engine it is of and wherever it ran: the chats of Atlas, and the sessions `omp`, `claude` and `codex` keep themselves, a terminal outside Atlas included (`opencode` and ACP agents: the ones that began in Atlas). What is open now comes first, then the newest. An agent's helpers, a crewmate's tasks and a session nothing was said in are not conversations of yours, so they are left out. `chat_sessions` of `atlas hostd` answers the same to every client.

`atlas chat open --agent <engine> --session <id>` goes on with one in a chat, in the folder it began in. When that folder is gone (a deleted worktree), it goes on in `--cwd` as a new session that is given the text of the conversation. A session that a terminal of Atlas has is refused until the agent there is quit; `outside: true` in `--json` says that something else wrote in it less than a minute ago.

### The model a chat runs

A new chat runs what you set up in the engine itself: Claude Code's `settings.json`, Codex's `config.toml`, the `default` role of omp, OpenCode's `opencode.json`, each with the project's own file over yours. Atlas keeps no default of its own and never asks you to pick. `atlas chat models --cwd <folder>` says what that is there: `*` marks the model, and in `--json` each engine has `default: {model, effort, mode}` and each model of omp its `roles`. The engine is asked in the folder only once you trust what the folder would run (`untrusted: true` until then); no turn starts, and nothing of yours is changed.

A model or an effort you choose in a chat is that chat's. The permission mode you choose goes on to your next chats of that engine. Until you choose one, the engine's own rules apply: omp, for instance, allows everything unless `tools.approvalMode` says otherwise. omp takes a mode only when it starts, so a change made while it works starts with your next message.

### What `/` starts

`atlas chat commands <chat>` lists what the engine of a chat takes after `/`: its commands with their arguments and sub-commands, the skills it found and the prompts of its MCP servers. The engine is asked, so a skill you add is there without an update of Atlas. A name in place of the chat (`claude`, `codex`, `omp`) lists what that engine has outside any project. In `--json`, `run` is what to send when it is not `/name` (`$bun` in codex, `/skill:bun` in omp), `midway: true` says that it also works in the middle of a message, and `here: false` that the engine has not started in this folder yet, so the project's own are missing.

### Point at something with `@`

A message may name things with `@`, from the app or from `atlas chat send`, whatever the engine:

- `@src/cart.ts`: a file of the folder, `@.logs/web.log` among them. The engine reads it by itself.
- `@changes`: what is not committed in the folder.
- `@session:<name>-<id>`: another conversation of this computer. The `mark` of each row of `atlas chat sessions --json` is this. The engine is given its newest words (up to 24 KB, at most three conversations in a message), and is told when the beginning is left out.
- `@mcp:<server>`: an MCP server of the engine, by the name `atlas chat commands <chat>` lists it with, beside how it stands where the engine says so (claude and codex do; for omp the names come from its files).

The text stays as you wrote it in the conversation; what the marks stand for goes to the engine after it.

### Ask on the side

`atlas chat aside <chat> <question>` asks the chat's engine something beside its turn (what `/btw` does in the app) and prints the answer. The engine answers from the conversation as it stands; the turn, the queue and what waits for an answer go on, and neither the question nor its answer enters the conversation or is carried to another engine. Asked while another one is being answered, it waits for it. `--after <id>` goes on with an earlier one, and without a question the last 20 are printed with their ids. claude answers it with its own side question, omp with its `btw`, and codex in a fork of the thread that only reads and is not kept; opencode and ACP agents have none, and refuse with `chat.unsupported`. With no turn running the engine is started for it, under the same trust as a message. A question that got no answer exits with 8, a stopped one with 9.

### Engines and what each can do

| `--agent` | Add to a running turn | Permission cards | Questions | Pictures | Model | Effort | Permission mode | Hand over to a terminal |
|---|---|---|---|---|---|---|---|---|
| `claude` | yes | yes | yes | yes | yes | yes | yes | yes |
| `omp` | yes | yes | yes | yes | yes | yes | no | yes |
| `codex` | yes | yes | yes | yes | yes | yes | no | yes |
| `opencode` | no | no | no | no | yes | no | no | no |
| any ACP agent | no: the message waits | yes, when the agent asks | no | if declared | if offered | if offered | if offered | no |

**ACP agents** speak the [Agent Client Protocol](https://agentclientprotocol.com) version 1 over stdio: `gemini`, `copilot`, `cursor`, `qwen`, `opencode-acp` and `omp-acp`. Atlas asks the agent what it can do, so abilities show after its first message, and a picture is taken only then. The agent's files are read and written inside the chat's folder only, and its commands run in that folder. Atlas never answers a permission request for you. Sign in with the agent's own command; when it says you are not signed in, the chat tells you which. An agent that speaks a newer protocol version is refused.

Any other ACP agent is added in `~/.atlas/desktop/settings.json`, and is then an `--agent` of its own:

```json
{ "acpAgents": [{ "id": "mine", "label": "Mine", "command": "my-agent", "args": ["--acp"] }] }
```

`id` is `a-z0-9-`, at most 32 characters, and not the name of a listed agent. The chat of an ACP agent asks you to trust a folder that has settings any coding agent is known to load.

- **`send`** prints the message's client id (yours with `--client-id`, else a new one). The same id is never sent twice, so sending again after a failure or a lost connection is safe. While a turn runs the message is queued; `--now` adds it to the running turn where the engine can.
- **`follow`** prints the events of one turn (`--turn`, the client id of its message; else the running or the last one), first from the record and then live, and exits when the turn ends. With `--json` each line is one event object.
- **`export`** writes the record as Markdown or, with `--json`, JSON. `--debug` adds the engine's raw frames with secrets scrubbed.
- **`models`** waits up to `--wait` seconds (default 30) for the engines and names the ones that did not answer (`unanswered` with `--json`).
- **`--dry-run`** says what would be lost without doing it: `delete`, `stop`, `switch`, `open --terminal`.
- **A person's acts.** `answer`, `trust`, `switch --mode`, `open --terminal`, `export --debug` and `delete` are refused inside an agent's session (the shell of Claude Code, Codex, omp, opencode or a crewmate), for its own chat and for any other. No MCP tool does them.
- **Folder trust.** `trust <dir>` only lists what the folder would run and exits `6` with the command that grants it: `trust <dir> --digest <digest>` trusts exactly that list, and is refused if the folder changed since. No engine starts in a folder you have not trusted: `send` fails with `chat.folder_not_trusted`, lists what the folder would run (hooks, MCP servers, extensions) and gives that command for the chat's own folder.

**Limits of "only a person".** It reads the environment of the command, so it is a guard against an agent's ordinary command, not a wall against a hostile program:

- A program of your own user can write to hostd's socket itself (it could edit hostd's files too).
- `sudo`, `env -i` or a `tmux` server you started drop the markers, so an agent behind them counts as you; a `tmux` server an agent started makes you count as the agent.
- Only Claude Code, Codex, omp, opencode, crewmates and engines started by a chat carry a marker. Another agent you start by hand counts as you.

With `--json` a failure is `{"error": {"code", "message", "args", "next"}}` on stdout; `next` is the command to run.

| Exit code | Meaning |
|---|---|
| `0` | Done. `follow`: the turn ended well |
| `1` | Any other failure |
| `2` | Wrong usage |
| `3` | No such chat, turn, engine, request or queued message |
| `4` | `atlas hostd` is not running, or has no chat |
| `5` | Refused: only a person can do this |
| `6` | The folder is not trusted |
| `7` | The chat's state does not allow it (a turn runs, a terminal has the session, the engine cannot, its record cannot be read, too many chats) |
| `8` | The turn failed, or the message was not sent |
| `9` | `follow`: the turn was stopped |

| Code | Next command |
|---|---|
| `chat.folder_not_trusted` | `atlas chat trust <folder> --agent <agent> --digest <digest>` |
| `chat.session_in_terminal` | quit the agent in that terminal, then `atlas chat open <chat>` (`atlas term kill <pty>` only for a terminal started for that session) |
| `chat.no_rule` | `atlas chat answer <chat> <request> --allow` (`--always` needs a rule the request names) |
| `chat.message_removed` | `atlas chat queue <chat>` |
| `chat.picture_gone` | send the message again with `--image` |
| `chat.upgrading` | the same command, after a moment |
| `hostd.request_too_large` | send a shorter text |
| `chat.hostd_down`, `chat.hostd_old` | `atlas hostd`, `atlas hostd --reconcile` |
| `chat.unknown_conversation` | `atlas chat list` |
| `chat.record_newer` | `atlas update` |
| `chat.record_unreadable`, `chat.too_many` | `atlas chat delete <chat>` |
| `chat.store_failed` (also from `send` and `queue`) | `atlas doctor` |

## `atlas hostd` (hidden)

```text
atlas hostd [--dir PATH] [--status | --stop | --upgrade | --check | --restart | --reconcile [--choice ask|idle|later]]
```

The terminal/exec daemon behind Atlas Desktop, started by the app. `--status` prints its info (exit 1 when down); `--stop` ends it and its terminals; `--upgrade` replaces the running daemon with this binary while keeping every terminal alive. `--check` prints whether it is older than this binary (version, uptime, running terminals, what is off, the fix commands; exit 0 current, 3 stale, 1 not running); `--reconcile` brings it to this binary (live handoff when it can, silent restart when no terminal runs, otherwise it asks, or follows `--choice`; exit 0 also when it is not running); `--restart` ends its terminals, starts a fresh daemon and verifies it. A daemon with no running terminal, no client and no paired phone for 10 minutes (`ATLAS_HOSTD_IDLE_SECS`) exits by itself. `--dir` (or `ATLAS_HOSTD_DIR`) moves its socket, token and scrollback away from `~/.atlas`, which is also how it runs on SSH hosts.

## `atlas install` (hidden)

```text
atlas install [--dir <DIR>]   # default ~/.atlas/bin
```

Copies the running binary to `<dir>/atlas`, configures `PATH` for fish, zsh and bash (skipped when the directory is already in `PATH`), and installs the bundled skills. Used by the manual install; see [Installation](installation.md#manual-install).

## `atlas setup`

```text
atlas setup                                   # detect agents on PATH, print status + next commands
atlas setup --offer [--json]                  # ask per agent found and not set up; no terminal: list only
atlas setup omp|claude-code|codex|opencode [--scope user|project] [--apply] [--force] [--uninstall] [--dry-run] [--json]
```

One-command agent integration for [OMP, Claude Code and Codex](agents.md). Each variant installs the `atlas` MCP server entry, makes the bundled skills available to that agent (Codex shares OMP's `~/.agents/skills`; Claude Code gets `~/.claude/skills`) and registers hooks that inject `atlas dev --status` at session start and refuse to start the interactive TUI. It is a **dry run** unless `--apply` is given; it merges into existing config without touching other entries (comments and key order kept), is idempotent, and only replaces or removes artifacts Atlas owns (`--force` overrides a foreign `atlas` entry). `--scope project` writes into the project (nearest `atlas.yaml` ancestor): `.omp/`, `.mcp.json` + `.claude/`, or `.codex/`. Overrides: `PI_CODING_AGENT_DIR`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `HOME`. Full details: [Agent setup](agents.md).

### `atlas hook` (hidden)

```text
atlas hook claude-code|codex <event>   # event JSON on stdin, response JSON on stdout
atlas hook claude-code|codex|omp guard # the agent guard alone
atlas hook git pre-push <remote> <url> # the agent guard as a git hook (refs on stdin, exit 1 refuses)
```

The command Claude Code and Codex run for the hooks that `atlas setup` registers. `session-start` and `pre-tool-use` answer the agent; `user-prompt-submit`, `post-tool-use`, `stop`, `stop-failure`, `session-end`, `notification` (Claude) and `permission-request` (Codex) only report the agent's state to Atlas Desktop when it runs in one of its terminals. Not meant to be run by hand (it is omitted from `--help`); `pre-tool-use` and `guard` also answer with the [agent guard](contributing.md#agent-guards). `stop` is the [stop gate](agents.md#the-stop-gate) and `post-tool-use` also tells the agent about a failed service. Except `pre-push`, it always exits 0 and prints nothing when it has no opinion. See [Agent setup](agents.md#what-the-hooks-do).

## `atlas skills`

```text
atlas skills list
atlas skills install [NAMES...] [--local]
atlas skills update [--local]
atlas skills status [--local] [--json]
```

Skills are agent instructions compiled into the `atlas` binary, so they always match its version (no network). `install` with no names installs all (`atlas`, `atlas-desktop`, `atlas-install`, `bun`); `update` rewrites installed skills whose content differs from the bundled copy. By default they go to `~/.agents/skills/` (tracked in `~/.atlas/.atlas-skills.json`), which OMP and Codex read (Claude Code reads `~/.claude/skills` instead; `atlas setup claude-code --apply` installs them there); `--local` uses `.agents/` in the current directory instead. `atlas setup omp|codex --apply` installs them too. `install` also refreshes the Claude Code and omp plugin copies that exist and removes skills Atlas no longer ships from all three places (an edited one is kept and reported). `status` shows every copy with its version and lists leftovers; `--json` prints the same.

## `atlas version`

Prints `atlas <version>`, the **channel** the build was cut for (`alpha`, `beta`, `stable`), the **commit** it was built from (`unknown` outside git), the **build id** (the linker's identity of the executable: the ELF GNU build id on Linux, the Mach-O UUID on macOS, the PDB signature on Windows, `none` where the executable has none) and the OS and architecture. Put the whole block in a bug report: the build id is what finds the symbols published for that release ([Symbols](release.md#symbols)).

```
atlas 1.5.0-alpha.25
  channel: alpha
  commit:  0123456789ab
  build:   56d6b439423186b782f314e535b5c103d49f3d15
  os:      linux
  arch:    x86_64
```

If the CLI panics it writes a crash report (`crash-<unix_ms>-<pid>.toml`, newest 20 kept) to its data directory and prints the issue tracker URL. A fault in the process itself (a segmentation fault, bus error, illegal instruction, arithmetic exception or abort; an access violation on Windows) leaves `crash-native-<unix_ms>-<pid>.toml` there too, in the same directory and with the same retention: the signal, the faulting address, the build (version, channel, commit, build id) and the raw stack addresses, and nothing else (no command line, environment or paths, since the handler cannot redact). Both kinds carry the build id and `load_bias`/`frames`, which `scripts/symbols.ts resolve` turns into functions and lines. Reports stay on your machine; tokens in the command line and message are redacted and your home directory is written as `~`, but review one before attaching it to an issue.

## `atlas uninstall`

```text
atlas uninstall [-y, --yes] [--purge] [--dry-run]
```

Lists what it will remove, then removes it after confirmation (skip with `--yes`; without a terminal and without `--yes` it refuses). By default that is what Atlas installed: the `atlas` command, the desktop app (a linked dev app loses only its link; on Linux also its launcher entry and icon and the leftovers of an interrupted update), the `# Atlas CLI` PATH lines it added to your shell startup files (never a line of your own), the update cache and the terminal host's sockets. Settings, the project list, worktrees, the update channel and the omp plugin in `~/.atlas` are **kept** and listed (on Linux also the app's WebKit store, crash reports and window state); `--purge` deletes all of `~/.atlas` and those too. `--dry-run` lists and exits. A step that fails is reported and the others still run. When a distro package owns `atlas`, the list names the package and its removal command (`sudo pacman -R …`, `sudo apt remove …`, `sudo dnf remove …`) and, after your confirmation, runs it as root; it never deletes a package's files itself. It does not touch the skills in `~/.agents/skills`. Details: [Installation › Uninstall](installation.md#uninstall).

## `atlas link` / `unlink`

For working on Atlas itself.

```text
atlas link [--dir <WORKSPACE>] [--no-build] [--desktop]
atlas unlink
```

`link` builds `atlas-cli` (unless `--no-build`), backs up `~/.atlas/bin/atlas` to `atlas.backup`, and replaces it with a symlink to `<workspace>/target/debug/atlas`; the swap is one rename, so a link that cannot be created (Windows without Developer Mode) leaves the release binary where it was, and a link left dangling by `cargo clean` is simply replaced. Run it inside the Atlas repo or pass `--dir`. The TUI shows a `⚡ linked` badge in this mode. `unlink` restores the backup; with no backup it turns the link into a plain copy of the dev build, so `atlas` keeps working (run `atlas update` for a release). `atlas install` leaves a linked or newer `atlas` alone too.

`--desktop` also builds a debug `Atlas.app` (`cargo tauri build --debug`) and makes `/Applications/Atlas.app` a symlink to it. A real install is moved to `~/.atlas/desktop/Atlas.app.backup` first. The app shows a **Dev build** badge, and its updates are paused. `unlink` restores the app as well.
