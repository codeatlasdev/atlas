//! MCP tool catalogue + implementations. Read tools work off files; control
//! tools go through the running atlas's control socket (`crate::control`).

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::logs::{self, MinLevel};
use crate::control::{self, Caller};
use crate::runtime::service::ServiceState;
use crate::status;

const DEFAULT_WAIT_SECS: u64 = 60;
const MAX_WAIT_SECS: u64 = 600;
const WAIT_POLL: Duration = Duration::from_millis(500);
/// A control command is only reported once the heartbeat shows the service left
/// its pre-command state, so wait_ready right after restart can't race the old "running".
const SETTLE_GRACE: Duration = Duration::from_millis(1500);

/// What an agent is told when nothing runs: it can start the stack itself.
const NOT_RUNNING: &str = "atlas dev is not running; start it with atlas_up";
/// Longest `atlas_up` waits for the runner's first heartbeat once its socket answers.
const UP_HEARTBEAT: Duration = Duration::from_secs(30);

/// Outcome of a tool: text for the agent, or an error text (`isError: true`).
pub type ToolResult = Result<String, String>;

/// How many tools `tools/list` returns.
#[cfg(test)]
pub(crate) fn tool_count() -> usize {
    tools().count()
}

/// One MCP tool. `control` is the control-socket command for tools that act on
/// the running atlas; read tools (`None`) are served from files in `call`.
pub(super) struct ToolDef {
    pub(super) name: &'static str,
    pub(super) description: &'static str,
    pub(super) schema: fn() -> Value,
    pub(super) control: Option<&'static str>,
}

/// Every tool, in the order the catalogue lists them.
fn tools() -> impl Iterator<Item = &'static ToolDef> {
    TOOLS
        .iter()
        .chain(super::agents::TOOLS)
        .chain(super::channels::TOOLS)
}

const TOOLS: &[ToolDef] = &[
    ToolDef {
        name: "atlas_status",
        description: "Is `atlas dev` running for this project, and what is the state of each service? Returns running flag, atlas pid, heartbeat age in seconds and per-service {name,state,port,hostname,url,health,exit_code,restarts,uptime_s,mem_mb,cpu,started_at,note,port_conflict,ready,probe_error,unhealthy_since,unhealthy_misses,unhealthy_lines,memory_rss,memory_trend,memory_trend_mb_min,budget_state,memory_leak} (url = what to open or curl: the name through the local proxy while it serves it, else http://localhost:<port>; exit_code = last exit of the process, null while running; uptime_s only while running; note = scheduler text such as `waiting for :3000 (12s)`; port_conflict = {pid,cmd,cwd} of the FOREIGN process that held the service's port at its last start, null otherwise: a dev server started outside atlas, not yours to kill: tell the user, whose options are to stop it themselves or change the service port; ready = result of the service's optional `ready:` probe, true|false, null when it has none; probe_error = why a `degraded` service is degraded (the failing ready probe's message, or the log line repeating); unhealthy_since/unhealthy_misses/unhealthy_lines = when a hung service stopped answering its liveness probe, how many probes it missed, and its last output at that moment; memory_rss = bytes of the service's whole process tree, null while it is not running; memory_trend = rising|flat|falling over the last ~5 min with memory_trend_mb_min as MB/min (null until ~30 s of data); budget_state = ok|warn|over against the service's `memory_warn` / `max_memory` (a `warn` service is `degraded` with probe_error `using 2.1 GB, over memory_warn 1.5 GB`); memory_leak = `leak suspected: +600 MB over 12 reloads` when RSS only grew from one reload/restart to the next, else null; call atlas_metrics for the series), `tunnel` ({state,local_port,ssh_host}, or null when no tunnel is running), and `setup` = last pre_command run {state: running|ok|failed, command, started_at, finished_at?, reason?} or null. State is one of starting|running|degraded|unhealthy|failed|stopped|disabled|suspended: `unhealthy` = process alive but not answering its health probe (hung); `degraded` = liveness passes but the ready probe fails or the same error keeps repeating in the log. Works even when atlas is not running (then running=false). Call this first when debugging a dev environment.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_work_status",
        description: "Read-only; starts nothing. What is going on in this repository, to read before you start or remove work: {ok, base, rows[], machine, missing[]}. One row per git worktree and per open pull request without one: {branch, head, worktree {path, main, holder {kind, id, reason}, mine, alive, processes, dirty, unpushed}, behind, conflicts, on_base, pr, ci, proof {at, by, fresh} (the last `atlas work check` of this tree), last_activity (unix s), group (here|working|needs_you|idle|can_go; rows come in that order), agents[], overlaps[] {branch, path, files, uncommitted, conflicts} (other worktrees changing the same files; `conflicts` is what a merge of the two heads would hit, uncommitted files are not tested), next (one command to run, or null), why, why_code, needs_person}. A source that could not be read (hostd, GitHub, a worktree) is in `missing`, never silently absent. The same document as `atlas work status --json`.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_metrics",
        description: "Memory of one service over time, to measure before/after a change without ad-hoc `ps` sampling. Returns {service, running, state, interval_s, samples: [[unix_s, rss_bytes], ...] (oldest first, one every `interval_s`, up to the last hour), rss_bytes, min_bytes, max_bytes, trend (rising|flat|falling, null until ~30 s of data), trend_mb_per_min, budget_state (ok|warn|over: against the service's `memory_warn` / `max_memory`), cycles (reloads and restarts the leak watch has counted), leak (`leak suspected: +600 MB over 12 reloads` while RSS only grows from one reload/restart to the next, else null)}. RSS is the whole process tree (on macOS the physical footprint). Pass `last` to get only the newest N samples. `running: false` (state null) means no live `atlas dev` owns the project: the series is what the last run left. Works from files while `atlas dev` runs; errors when it never ran here.",
        schema: schema_metrics,
        control: None,
    },
    ToolDef {
        name: "atlas_logs",
        description: "Tail service logs from .logs/<service>.log (ANSI already stripped, lines look like `HH:MM:SS [stdout|stderr] text`). Without `service`, all services are merged by timestamp. Use `level` to see only problems. Works even when atlas is not running (shows the last run). Project action output is logged too: pass `action:<label>` (e.g. `action:Run checks`) or the file name `action-run-checks` as `service`; without `service` action logs are merged in. Each output line is prefixed [service:line_no]. `service: \"audit\"` shows who restarted/stopped/started what (agents and the developer): `HH:MM:SS caller client tool target -> result`.",
        schema: schema_logs,
        control: None,
    },
    ToolDef {
        name: "atlas_logs_search",
        description: "Search service logs. `query` is a case-insensitive substring, or a regex when wrapped in slashes like /ECONNREFUSED|timeout/. Returns the most recent matches as [service:line_no] text. Set include_previous=true to also search the previous run's logs (<service>.prev.log).",
        schema: schema_logs_search,
        control: None,
    },
    ToolDef {
        name: "atlas_config",
        description: "Summary of the project config (atlas.yaml merged with atlas.local.yaml, or the stack detected from the project when there is no atlas.yaml): project name, source (\"file\" | \"detected\"), services {name, port, hostname, url, depends_on, command, enabled} and actions {key, label, confirm?}. Use it to learn valid service names and action keys/labels before calling control tools.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_url",
        description: "Where to open, curl or point a browser for one service: {service, hostname, url, port, state}. `url` is the service's name through the local proxy (`http://api.shop.localhost:7980`) while `atlas dev` serves it, else `http://localhost:<port>`; null for a service without a port. `state` is the service's state in the live run, null when atlas dev is not running (then the URL is what the config would serve). Use it instead of guessing `localhost:<port>`.",
        schema: schema_service,
        control: None,
    },
    ToolDef {
        name: "atlas_share",
        description: "Open a PUBLIC https URL to one running service through a cloudflared quick tunnel (no account), for a webhook, a phone off the network or a reviewer: returns {service, url, provider, pid}. Idempotent: a service already shared returns its open share. The tunnel goes through the local proxy with the service's name as Host, so nothing restarts; it closes when the run stops serving the service, or with `stop: true`. Open shares are listed under `shares` in atlas_status. Denied to agents unless atlas.yaml allows it (`agents: { share: allow }` or `{ share: { allow: [web] } }`): the URL puts the service on the internet, so never open one the developer did not ask for. Needs `cloudflared` installed.",
        schema: schema_share,
        control: None,
    },
    ToolDef {
        name: "atlas_config_explain",
        description: "The config a run would use, before starting anything: per service {hostname, url, port, command {written, runs, source}, dir, depends_on, health, ready_log, enabled, autostart, env}, each value with its `source` and `line` (the 1-based line in atlas.yaml / atlas.local.yaml, null for other sources) (`atlas.yaml`, `atlas.local.yaml`, `auto` for a leased port, `env_files`, `atlas` for what atlas injects, `default`). `command.runs` is the command after `${service.field}` references and framework port flags. Env values that look secret are `[redacted]`. Pass `service` for one service.",
        schema: schema_explain,
        control: None,
    },
    ToolDef {
        name: "atlas_up",
        description: "Start this project's stack in the background (the `atlas dev --detach` runner) and return its status once the runner is up and has written its first heartbeat. Idempotent: when atlas dev is already running (yours or the developer's) it starts nothing and returns the current status with `started: false`. Pass `wait_ready: true` to also block until every service is running and healthy (same wait as atlas_wait_ready, `timeout_s` 1-600, default 60); otherwise services are still starting: call atlas_wait_ready. The developer's later `atlas dev` attaches to this runner instead of starting a second one, and `atlas dev stop` stops it; there is NO tool that stops the whole stack. This is the only way for you to start the stack: never run `atlas dev` in a shell. Needs a valid atlas.yaml (or a detectable project); an invalid one is returned as the error. The project's `agents:` policy may deny it (key `up`, allowed by default): then ask the developer to start it.",
        schema: schema_up,
        control: None,
    },
    ToolDef {
        name: "atlas_reload",
        description: "Re-read atlas.yaml and atlas.local.yaml in the running `atlas dev` runner (the one atlas_up starts; an `atlas dev` that owns a terminal cannot reload) and apply only what changed: services whose block changed are restarted, new ones are started (after their dependencies), removed ones are stopped, every other service keeps running with the same pid. The file is validated like `atlas config check` first: when it is invalid nothing changes and the error is returned. Returns {reloaded, added, removed, restarted, unchanged, needs_restart}: actions and `env_files` follow the new file; `needs_restart` names what only a new `atlas dev` applies (`agents`, `infra`, `tunnel`). A terminal attached to the runner keeps its old service list until it attaches again. Call atlas_wait_ready afterwards. Errors if atlas dev is not running (use atlas_up). The project's `agents:` policy may deny it (key `reload`, allowed by default): then ask the developer to run it.",
        schema: schema_no_args,
        control: Some("reload"),
    },
    ToolDef {
        name: "atlas_restart_service",
        description: "Restart one service in the running `atlas dev` (stop, then start). Returns once the request is accepted, unless `wait: true`: then it also blocks until the service is running and healthy again (same wait as atlas_wait_ready, `timeout_s` 1-600, default 60) and fails with its last errors when it does not come back. Without `wait`, call atlas_wait_ready to wait for it. Errors if atlas dev is not running (atlas_up starts it). The project's `agents:` policy may deny it: then ask the developer to run it.",
        schema: schema_restart,
        control: Some("restart_service"),
    },
    ToolDef {
        name: "atlas_stop_service",
        description: "Stop one service in the running `atlas dev` and mark it disabled (health checks skip it, it will not auto-restart). Undo with atlas_start_service. Errors if atlas dev is not running. The project's `agents:` policy may deny it: then ask the developer to run it.",
        schema: schema_service,
        control: Some("stop_service"),
    },
    ToolDef {
        name: "atlas_start_service",
        description: "Start a stopped/disabled/failed service in the running `atlas dev`. Errors if atlas dev is not running. The project's `agents:` policy may deny it: then ask the developer to run it.",
        schema: schema_service,
        control: Some("start_service"),
    },
    ToolDef {
        name: "atlas_run_action",
        description: "Run an atlas.yaml action (e.g. migrations, db push) in the running `atlas dev`, by key or label (see atlas_config). Actions with a `confirm` message are destructive: the call is REFUSED and the confirm text returned until you pass confirmed=true — only do that after the user agreed. Services listed in the action's pause_services are paused while it runs. Errors if atlas dev is not running. The project's `agents:` policy may deny it: then ask the developer to run it.",
        schema: schema_run_action,
        control: Some("run_action"),
    },
    ToolDef {
        name: "atlas_hygiene",
        description: "Look-only report of what Atlas and agents left behind on this machine: orphaned processes (processes Atlas started for a session whose owner died, found by the ATLAS_SESSION tag on Linux and by what the owner recorded under its roots on macOS/Windows: browsers, dev servers; pid, name, owner label, project), disk per project (target, node_modules, .logs, worktrees), registered temp/cache dirs against their caps, and heavy dirs Spotlight indexes (macOS). Changes nothing. Freeing is the user's call: tell them to run `atlas doctor --hygiene --fix` (or use the Hygiene section of Atlas Desktop), which ends only those orphans and deletes only dirs Atlas registered; target/, node_modules and worktrees are never removed.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_projects_tidy",
        description: "Keep Atlas's list of projects and worktrees true to git and the disk. Only Atlas's records change: no folder, branch or git worktree is ever touched. A worktree leaves when its repository answers and git no longer lists it (or lists it prunable) and the folder is gone; unmounted volumes, unreadable folders, SSH hosts and locked worktrees are kept. Returns {applied, removed, moved, added, kept (with why), batch}. Dry run unless `apply: true`; `projects: true` also drops projects whose folder is gone for sure; `undo: true` takes back the last applied run.",
        schema: schema_tidy,
        control: None,
    },
    ToolDef {
        name: "atlas_wait_ready",
        description: "Block until a service (or all services when omitted) is running and healthy, polling the live status. `running` already includes the service's `ready:` probe when it has one: a `degraded` (ready probe failing / repeated errors) or `unhealthy` (hung) service is still waited for. Fails fast if the service enters `failed`; on timeout returns the current states plus, for each blocking service, the failing probe's message (degraded) or since-when and last output lines (unhealthy). Typical use: atlas_restart_service then atlas_wait_ready. `suspended` and `disabled` services are not waited for when waiting on all.",
        schema: schema_wait_ready,
        control: None,
    },
    ToolDef {
        name: "atlas_machine_why",
        description: "Read-only. Why is this computer slow? Every process grouped by owner, so you can tell your own load from another session's. Also lists `outside_queue[]`: test suites and builds running without a heavy-queue slot, each with project, seconds, cpu, mem, `queued` (the command through the queue) and `atlas_yaml` (the action line to add). Returns {cores, load, mem_available_pct, mem_total_bytes, pressure (ok|warn|critical, null where the OS says nothing), swap_used_bytes (null on Windows), disk, total: {processes, cpu, mem}, groups[]}; each group is {session (null: nothing in Atlas started it), name (session label or app), pid (the first process of an agent started outside Atlas, one row each, else null), project, suspected (owner or project read from a command line, not recorded), processes, cpu (percent of one core), mem (bytes), runs[]: {what: agent|tests|build|dev_server|browser|other, name, processes, cpu, mem}}, heaviest memory first; together they are the total (light outside apps are summed as `other`). Works without `atlas dev`. Only report: never kill a process you did not start.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_heavy_status",
        description: "Read-only. The machine-wide queue of heavy jobs (builds, test suites, benches) shared by every project, worktree and agent on this machine: {slots, load, mem_available_pct, running[], queued[]}; each job has {label, command, cwd, project, pid, state, queued_at, started_at (unix ms), age_s, avg_s (average of past runs of the label), eta_s (seconds until it ends, or starts)}. While the computer is short of memory it also has pressure_episode {since, cause: {name, project, session, mem}}: run a narrow test, not the whole suite. Works without `atlas dev`. Agents MUST run heavy commands (cargo build/test, bun run check, e2e, benches) through `atlas work run --heavy [--label X] -- <cmd…>`, never directly: it waits its turn (at most `slots` jobs run at once, first come first served), passes stdout/stderr through and returns the command's exit code. Check this tool to see who holds the slots and how long the wait will be.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_heavy_submit",
        description: "Queue an atlas.yaml action (a build, a test suite) as a heavy job and return at once with {id, label, log, wait}; follow it with atlas_heavy_wait. Use it instead of running a long command yourself: your tool deadline cannot kill the wait, and waiting again never starts it twice. The job is cancelled when your session ends. Only declared actions, by key or label (see atlas_config); an action with a `confirm` message is refused until confirmed=true, after the user agreed. Any other command: `atlas work run --heavy --detach --json -- <cmd>` in your shell.",
        schema: schema_run_action,
        control: None,
    },
    ToolDef {
        name: "atlas_heavy_wait",
        description: "Read-only; starts nothing. What became of a job submitted with atlas_heavy_submit or `atlas work run --heavy --detach`: {id, label, state, exit_code, position, eta_s, log}, where state is queued | running | done | cancelled | lost and `log` is the file with its output. Returns as soon as it ends, or after timeout_s (default 60, at most 240) with where it stands: call again to keep waiting.",
        schema: schema_heavy_wait,
        control: None,
    },
    ToolDef {
        name: "atlas_last_result",
        description: "Read-only. The last outcome of a task, atlas.yaml action or command that ran through the machine-wide task cache (`atlas work run --cache`, or an action with a `cache:` block), whichever worktree or agent ran it: {name, command, project, key, hit, exit, duration_ms, at (unix ms), log_tail (last ~2 KiB, both streams), saved_ms (only on a hit)}. `hit: true` means the result came from the cache and nothing ran (duration_ms is how long the command took when it really ran); `hit: false` means it ran. Failures are reported too (exit != 0) although only exit 0 is cached. Ask before rerunning a build or test suite: if another agent already ran it on the same bytes, `atlas work run --cache -- <cmd>` returns that result in milliseconds. `name` is the action label, the `--label` or the command line. Works without `atlas dev`.",
        schema: schema_last_result,
        control: None,
    },
    ToolDef {
        name: "atlas_affected",
        description: "Read-only; starts nothing. What a change affects, so you run the few things it can break instead of the whole suite: {source, base, files_from, files, tasks, tests, routes, builds}. `files` defaults to this worktree's change: committed since the merge base with `base` (default origin/main, else main), plus staged, unstaged and untracked files (ignored files do not count); pass `files` (project-relative or absolute paths) to ask about a change you have not made yet. `source` says which graph answered: `command` (the project's plugin declared as `affected: {command}` in atlas.yaml, e.g. its test graph or route-impact script), `rules` (the `affected: {rules}` the project declared: globs to tasks, tests, routes, builds) or `cache_inputs` (fallback: the atlas.yaml actions whose `cache.inputs` globs match a changed file, listed in `tasks` by label; `tests`, `routes` and `builds` are empty then because nothing declares them). Empty lists mean nothing declared is affected. A failing plugin is an error, never a silent fallback. Next: `atlas_estimate` the tasks, then run them with `atlas work run --cache` (add `--heavy` for builds and suites).",
        schema: schema_affected,
        control: None,
    },
    ToolDef {
        name: "atlas_estimate",
        description: "Read-only; runs nothing. What running a task would cost right now: {name, command, project, runs, median_ms, p90_ms, sources, would_hit, saved_ms, key, key_error, run_with, note, queue}. The duration is the median and p90 of runs that really happened (the task cache's recorded runs, else the heavy queue's history of the same label; `runs: 0` and null durations when it never ran: no guess is made). `would_hit: true` means an identical run (same command, same input bytes as on disk now, same declared env and tools) is stored, so `run_with` returns it in milliseconds from any worktree and `saved_ms` is what that saves; it turns false the moment you edit an input. `queue` is the machine-wide heavy queue: {slots, running, queued, load, mem_available_pct, wait_eta_s (seconds until a slot frees for you, 0 when one is free, null when unknown)}: with many jobs ahead, run the cheap checks first. Pass `action` (an atlas.yaml action label or key; its `cache:` block defines the key) or `command` (+ optional `inputs`/`outputs`/`env`/`tools`/`label`, the same as the `atlas work run --cache` flags, so the key matches). An action without a `cache:` block has durations but no key (`note` says so). `run_with` is the exact command line to run it through the cache.",
        schema: schema_estimate,
        control: None,
    },
    ToolDef {
        name: "atlas_crew_dry_run",
        description: "Read-only; starts no agent, spends no token and touches no repository. Rehearses a policy or trigger change of an Atlas Crew crewmate against a recorded task, and says what the crew server would decide: {report, id, crewmate, engine, replay, overlay, spent, recorded_usage, steps, summary}. Each step is an `event` (what the start gate did with an event: fired or skipped, and why), a `call` (the decision on a tool call of the recording: `decision` allow, hold or deny, its `source` (rail, policy, default, mode, grant), the `rule` and its file, the journal `class`) or an `end`. With `policy` or `triggers` the recording is played twice, on the crew as it is and with your change applied to a copy, and each step carries what it said `before`; `summary.changed` counts the decisions that moved. Calls after the first held or denied one are marked `after_stop`: a real agent would have taken another path. Use it after you edit a policy file or a trigger, before the owner applies it. Reads the hostd directory (default: this computer's) and writes nothing in it.",
        schema: super::crew_dry_run::schema,
        control: None,
    },
    ToolDef {
        name: "atlas_chat_list",
        description: "The chats of this computer's project agents (claude, codex, omp, opencode), newest first: {chats: [{conversation, agent, cwd, session_id, running, queued, released, updated_ms}]}. Read-only. Needs `atlas hostd` running.",
        schema: super::chat::schema_list,
        control: None,
    },
    ToolDef {
        name: "atlas_chat_read",
        description: "One project chat: {conversation, agent, cwd, running, events, truncated}: the newest events (messages, tool calls, permission requests), `last` of them (default 100). Read-only. A request waiting for permission is the person's to answer: no tool answers it.",
        schema: super::chat::schema_read,
        control: None,
    },
    ToolDef {
        name: "atlas_chat_models",
        description: "The models of every engine installed here, as each engine says: {engines: {<agent>: {status, models, efforts, default, modes, capabilities}}}. `default` is what the person set up for it (with `cwd`, in that project): leave the model out of atlas_agent_start to use it. Cached; `refresh` asks again. Starts no turn and spends no token.",
        schema: super::chat::schema_models,
        control: None,
    },
    ToolDef {
        name: "atlas_chat_send",
        description: "Send a message to a project chat: {conversation, client_id, state, queued}. It starts a turn of that engine on the person's account (spends tokens), or waits in the queue while one runs. The same `client_id` is never sent twice. Fails with `chat.folder_not_trusted` in a folder the person has not trusted: ask them to. The project's `agents: { chat }` policy may deny it.",
        schema: super::chat::schema_send,
        control: None,
    },
    ToolDef {
        name: "atlas_chat_tell",
        description: "Say something to one running helper (subagent) of a project chat: {conversation, helper, client_id, state}. Only where the engine takes it (omp); else `chat.unsupported`, and a helper that ended is `chat.helper_gone`: send the words to the main agent with atlas_chat_send. The project's `agents: { chat }` policy may deny it.",
        schema: super::chat::schema_tell,
        control: None,
    },
    ToolDef {
        name: "atlas_chat_queue",
        description: "The messages waiting for a chat's turn to end: {items, paused}. An agent takes out only what it queued (`op` remove); editing, moving and resuming the queue are the person's. Changing is under the project's `agents: { chat }` policy.",
        schema: super::chat::schema_queue,
        control: None,
    },
    ToolDef {
        name: "atlas_chat_stop",
        description: "Stop the running turn of a project chat: {stopping}. The queue pauses. `dry_run` only says what would stop. The project's `agents: { chat }` policy may deny it.",
        schema: super::chat::schema_stop,
        control: None,
    },
    ToolDef {
        name: "atlas_agents",
        description: "The other coding agents live on this computer: {agents: [{name, engine, worktree, state, now, you}], quiet}. `name` is how you write to one. Read-only. Needs `atlas hostd` running.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_agent_send",
        description: "Write to another agent: {id, state, to}. This, not your engine's own agent messaging, is how you reach other sessions. It arrives without interrupting a permission prompt or a person's draft, and is not an order: the receiver is told it is from an agent. There is no limit on how much you talk; a burst or the same text again is delivered later (`slowed_secs`). Refused (`mail.refused`, with `next_tool`): the talk is off, or that agent may do more than you.",
        schema: super::agents::schema_send,
        control: None,
    },
    ToolDef {
        name: "atlas_agent_ask",
        description: "Ask another agent and wait for its answer: {id, reply}. When the wait runs out it fails with `mail.wait_ran_out`; the question stays and `next` says how to go on waiting.",
        schema: super::agents::schema_ask,
        control: None,
    },
    ToolDef {
        name: "atlas_agent_reply",
        description: "Answer a message you were given, by its id: {id, state, to}. The answer goes back to whoever wrote it.",
        schema: super::agents::schema_reply,
        control: None,
    },
    ToolDef {
        name: "atlas_agent_inbox",
        description: "The messages other agents and your person sent you: {messages: [{id, from, text, kind, state}]}; reading takes them. Use it when told a message is waiting. Answer one with atlas_agent_reply and its id.",
        schema: schema_no_args,
        control: None,
    },
    ToolDef {
        name: "atlas_agent_read",
        description: "What another agent said last: {name, state, text}. Read-only: nothing is sent to it.",
        schema: super::agents::schema_read,
        control: None,
    },
    ToolDef {
        name: "atlas_agent_start",
        description: "Start a helper of any engine (claude, codex, omp, opencode) in a chat of its own, with no more permission than yours: {id, conversation, name}. Its result is written to you when it ends; do not poll it.",
        schema: super::agents::schema_start,
        control: None,
    },
];

pub(super) fn schema_no_args() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn schema_last_result() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": {"type": "string", "description": "Action label, `atlas work run --label` value or the exact command line."},
            "project": {"type": "string", "description": "Only runs of this project (the folder name of its root). Omit for any."}
        },
        "required": ["name"],
        "additionalProperties": false
    })
}

fn schema_affected() -> Value {
    json!({
        "type": "object",
        "properties": {
            "files": {"type": "array", "items": {"type": "string"}, "description": "Changed files, relative to the project root (absolute paths inside it work too). Omit to use this worktree's change from git."},
            "base": {"type": "string", "description": "Ref the change is measured against (merge base with HEAD). Default origin/main, else main, else master. Ignored when `files` is given."}
        },
        "additionalProperties": false
    })
}

fn schema_estimate() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "description": "An atlas.yaml action, by label (case-insensitive) or key (see atlas_config). Give this or `command`."},
            "command": {"type": "string", "description": "A command line, as you would pass it to `atlas work run --cache -- <cmd>`. Give this or `action`."},
            "label": {"type": "string", "description": "With `command`: the `atlas work run --label` it runs under (its history is looked up by it). Default: the command line."},
            "inputs": {"type": "array", "items": {"type": "string"}, "description": "With `command`: the `--input` globs (default: every file git would not ignore)."},
            "outputs": {"type": "array", "items": {"type": "string"}, "description": "With `command`: the `--output` paths."},
            "env": {"type": "array", "items": {"type": "string"}, "description": "With `command`: the `--env` variable names."},
            "tools": {"type": "array", "items": {"type": "string"}, "description": "With `command`: the `--tool` programs."}
        },
        "additionalProperties": false
    })
}

fn schema_heavy_wait() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": {"type": "string", "description": "The id atlas_heavy_submit or `atlas work run --heavy --detach` returned."},
            "timeout_s": {"type": "integer", "minimum": 0, "maximum": 240, "default": 60, "description": "How long to wait for the job to end before answering with where it stands."}
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

/// Run our own binary and hand back what it printed: its stdout when it printed one, else its error.
async fn atlas_json(cwd: Option<&Path>, args: &[&str]) -> ToolResult {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args(args)
        .env(atlas_core::lang::ENV, atlas_core::lang::DEFAULT)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("cannot run atlas: {e}"))?;
    let printed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if printed.is_empty() {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    } else {
        Ok(printed)
    }
}

/// `atlas_heavy_submit`: a declared action into the queue, under the same rules as running it.
async fn heavy_submit_tool(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    let name = opt_str(args, "action")?.ok_or("'action' is required")?;
    let (cfg, _) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT)
        .map_err(|e| format!("{e:#}"))?;
    let action = super::affected::find_action(&cfg, name).ok_or_else(|| {
        let labels: Vec<&str> = cfg.actions.iter().map(|a| a.label.as_str()).collect();
        format!(
            "unknown action '{name}'. Known actions: {}",
            labels.join(", ")
        )
    })?;
    let confirmed = args.get("confirmed").and_then(Value::as_bool) == Some(true);
    if let Some(text) = action.confirm.as_ref().filter(|_| !confirmed) {
        return Err(format!(
            "'{}' asks for confirmation: {text}. Pass confirmed=true only after the user agreed.",
            action.label
        ));
    }
    if caller.is_agent() {
        let key = action.key.to_string();
        if let atlas_config::Verdict::Denied(msg) =
            cfg.agents
                .decide("run_action", name, &[&key, &action.label])
        {
            return Err(msg);
        }
    }
    atlas_json(
        Some(root),
        &[
            "run",
            "--heavy",
            "--detach",
            "--json",
            "--label",
            &action.label,
            "--",
            &action.command,
        ],
    )
    .await
}

async fn heavy_wait_tool(args: &Value) -> ToolResult {
    let id = opt_str(args, "id")?.ok_or("'id' is required")?;
    let timeout = opt_u64(args, "timeout_s")?
        .unwrap_or(60)
        .min(240)
        .to_string();
    // `--` keeps an id that starts with a dash from being read as a flag.
    atlas_json(
        None,
        &["heavy", "wait", "--timeout", &timeout, "--json", "--", id],
    )
    .await
}

fn schema_explain() -> Value {
    json!({
        "type": "object",
        "properties": {"service": {"type": "string", "description": "Only this service (see atlas_config); omit for every service."}},
        "additionalProperties": false
    })
}

fn schema_service() -> Value {
    json!({
        "type": "object",
        "properties": {"service": {"type": "string", "description": "Service name exactly as in atlas.yaml (see atlas_config)."}},
        "required": ["service"],
        "additionalProperties": false
    })
}

fn schema_share() -> Value {
    json!({
        "type": "object",
        "properties": {
            "service": {"type": "string", "description": "Service name exactly as in atlas.yaml (see atlas_config)."},
            "stop": {"type": "boolean", "description": "Close the service's open share instead of opening one."}
        },
        "required": ["service"],
        "additionalProperties": false
    })
}

fn schema_restart() -> Value {
    json!({
        "type": "object",
        "properties": {
            "service": {"type": "string", "description": "Service name exactly as in atlas.yaml (see atlas_config)."},
            "wait": {"type": "boolean", "default": false, "description": "Block until the service is running and healthy again."},
            "timeout_s": {"type": "integer", "minimum": 1, "maximum": MAX_WAIT_SECS, "default": DEFAULT_WAIT_SECS, "description": "With `wait`: give up after this many seconds (default 60, max 600)."}
        },
        "required": ["service"],
        "additionalProperties": false
    })
}

fn schema_up() -> Value {
    json!({
        "type": "object",
        "properties": {
            "wait_ready": {"type": "boolean", "default": false, "description": "Also block until every service is running and healthy (a started stack is otherwise still starting)."},
            "timeout_s": {"type": "integer", "minimum": 1, "maximum": MAX_WAIT_SECS, "default": DEFAULT_WAIT_SECS, "description": "With `wait_ready`: give up after this many seconds (default 60, max 600)."}
        },
        "additionalProperties": false
    })
}

fn schema_metrics() -> Value {
    json!({
        "type": "object",
        "properties": {
            "service": {"type": "string", "description": "Service name exactly as in atlas.yaml (see atlas_config)."},
            "last": {"type": "integer", "minimum": 1, "description": "Only the newest N samples (one every `interval_s`, 5 s by default). Omit for the whole retained series (up to 720)."}
        },
        "required": ["service"],
        "additionalProperties": false
    })
}

fn schema_logs() -> Value {
    json!({
        "type": "object",
        "properties": {
            "service": {"type": "string", "description": "Only this service, `action:<label>` for an action's output, `proxy:<service>` for the requests the local proxy forwarded to it, or `audit` for the audit trail of control calls. Omit for all merged."},
            "lines": {"type": "integer", "minimum": 1, "maximum": logs::MAX_TAIL, "default": logs::DEFAULT_TAIL, "description": "How many trailing lines to return."},
            "since_minutes": {"type": "integer", "minimum": 0, "description": "Only lines from the last N minutes (by the HH:MM:SS prefix, local time, max 1440)."},
            "level": {"type": "string", "enum": ["error", "warn"], "description": "error = errors only; warn = warnings and errors."}
        },
        "additionalProperties": false
    })
}

fn schema_logs_search() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "Substring, or /regex/."},
            "service": {"type": "string", "description": "Only this service, or `audit` for the control audit trail. Omit to search all."},
            "limit": {"type": "integer", "minimum": 1, "maximum": logs::MAX_SEARCH_LIMIT, "default": logs::DEFAULT_SEARCH_LIMIT, "description": "Max matches returned (the most recent ones are kept)."},
            "include_previous": {"type": "boolean", "default": false, "description": "Also search the previous run's logs (<service>.prev.log); useful right after a crash/restart."}
        },
        "required": ["query"],
        "additionalProperties": false
    })
}

fn schema_run_action() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "description": "Action key (single character) or label."},
            "confirmed": {"type": "boolean", "default": false, "description": "Set true only after the user approved the action's confirm text."}
        },
        "required": ["action"],
        "additionalProperties": false
    })
}

fn schema_tidy() -> Value {
    json!({
        "type": "object",
        "properties": {
            "apply": {"type": "boolean", "default": false, "description": "Write the changes (default: only report them)."},
            "projects": {"type": "boolean", "default": false, "description": "Also drop projects whose folder is gone for sure."},
            "undo": {"type": "boolean", "default": false, "description": "Undo the last applied run instead."}
        },
        "additionalProperties": false
    })
}

/// `atlas work tidy` in a child: the registry and git belong to the CLI, not to this crate.
async fn tidy_tool(args: &Value) -> ToolResult {
    let flag = |k: &str| args[k].as_bool().unwrap_or(false);
    let mut argv = vec!["wt", if flag("undo") { "untidy" } else { "tidy" }, "--json"];
    if !flag("undo") {
        argv.extend(flag("apply").then_some("--apply"));
        argv.extend(flag("projects").then_some("--projects"));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args(argv)
        .env(atlas_core::lang::ENV, atlas_core::lang::DEFAULT)
        .stdin(std::process::Stdio::null());
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("cannot run atlas: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn schema_wait_ready() -> Value {
    json!({
        "type": "object",
        "properties": {
            "service": {"type": "string", "description": "Service to wait for. Omit to wait for every service."},
            "timeout_s": {"type": "integer", "minimum": 1, "maximum": MAX_WAIT_SECS, "default": DEFAULT_WAIT_SECS, "description": "Give up after this many seconds (default 60, max 600)."}
        },
        "additionalProperties": false
    })
}

pub fn is_tool(name: &str) -> bool {
    tools().any(|t| t.name == name)
}

pub fn catalogue() -> Value {
    tools()
        .map(|t| json!({"name": t.name, "description": t.description, "inputSchema": (t.schema)()}))
        .collect()
}

/// Run a tool as the developer: what hostd does for Atlas Desktop on a remote host. The MCP
/// server never uses this; it goes through [`call_with`] with its client as an agent.
pub async fn call(root: &Path, name: &str, args: &Value) -> ToolResult {
    call_with(root, name, args, &Caller::Human).await
}

/// Run a tool. `caller` is the MCP client behind this connection: control tools carry it to
/// atlas dev, which applies the project's `agents:` policy and audits the call.
pub async fn call_with(root: &Path, name: &str, args: &Value, caller: &Caller) -> ToolResult {
    let Some(tool) = tools().find(|t| t.name == name) else {
        return Err(format!("unknown tool: {name}"));
    };
    if let Some(cmd) = tool.control {
        return control_tool(root, cmd, args, caller).await;
    }
    match name {
        "atlas_up" => up_tool(root, args, caller).await,
        "atlas_status" => status_tool(root),
        "atlas_work_status" => super::work_status::status(root).await,
        "atlas_metrics" => metrics_tool(root, args),
        "atlas_logs" => logs_tool(root, args),
        "atlas_logs_search" => search_tool(root, args),
        "atlas_config" => config_tool(root),
        "atlas_url" => url_tool(root, args),
        "atlas_share" => share_tool(root, args, caller).await,
        "atlas_config_explain" => explain_tool(root, args),
        "atlas_hygiene" => hygiene_tool().await,
        "atlas_projects_tidy" => tidy_tool(args).await,
        "atlas_machine_why" => machine_why_tool().await,
        "atlas_heavy_status" => heavy_status_tool(),
        "atlas_heavy_submit" => heavy_submit_tool(root, args, caller).await,
        "atlas_heavy_wait" => heavy_wait_tool(args).await,
        "atlas_last_result" => last_result_in(&atlas_core::taskcache::Cache::default_cache(), args),
        "atlas_affected" => super::affected::affected_in(root, args),
        "atlas_estimate" => super::affected::estimate_in(
            root,
            args,
            &atlas_core::taskcache::Cache::default_cache(),
            &atlas_core::heavy::Dir::default_dir(),
        ),
        "atlas_crew_dry_run" => super::crew_dry_run::call(args).await,
        "atlas_agents" => super::agents::list().await,
        "atlas_agent_send" => super::agents::send(args).await,
        "atlas_agent_ask" => super::agents::ask(args).await,
        "atlas_agent_reply" => super::agents::reply(args).await,
        "atlas_agent_inbox" => super::agents::inbox().await,
        "atlas_agent_read" => super::agents::read(args).await,
        "atlas_agent_start" => super::agents::start(args).await,
        "atlas_agent_wait" => super::agents::wait(args).await,
        "atlas_agent_stop" => super::agents::stop(args).await,
        "atlas_channels" => super::channels::list().await,
        "atlas_channel_read" => super::channels::read(args).await,
        "atlas_channel_send" => super::channels::send(args).await,
        "atlas_channel_create" => super::channels::create(args).await,
        "atlas_channel_leave" => super::channels::leave(args).await,
        "atlas_chat_list" => super::chat::list(args).await,
        "atlas_chat_read" => super::chat::read(args).await,
        "atlas_chat_models" => super::chat::models(args).await,
        "atlas_chat_send" => super::chat::send(root, args, caller).await,
        "atlas_chat_tell" => super::chat::tell(root, args, caller).await,
        "atlas_chat_queue" => super::chat::queue(root, args, caller).await,
        "atlas_chat_stop" => super::chat::stop(root, args, caller).await,
        _ => wait_ready(root, args).await,
    }
}

pub(super) fn opt_str<'a>(args: &'a Value, k: &str) -> Result<Option<&'a str>, String> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("'{k}' must be a string")),
    }
}

fn opt_u64(args: &Value, k: &str) -> Result<Option<u64>, String> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("'{k}' must be a non-negative integer")),
    }
}

fn status_json(root: &Path) -> Value {
    let mut v = match status::live_snapshot(root) {
        Ok(s) => json!({
            "running": true,
            "pid": s.pid,
            "heartbeat_age_s": s.age_secs,
            "services": s.services.iter().map(|r| json!({
                "name": r.name, "state": r.state, "port": r.port, "hostname": r.hostname, "url": r.url,
                "health": r.health,
                "exit_code": r.exit_code, "restarts": r.restarts, "uptime_s": r.uptime_s, "mem_mb": r.mem_mb, "cpu": r.cpu,
                "started_at": r.started_at, "note": r.note, "off": r.off,
                "port_conflict": r.port_conflict,
                "ready": r.ready, "probe_error": r.probe_error,
                "unhealthy_since": r.unhealthy_since, "unhealthy_misses": r.unhealthy_misses,
                "unhealthy_lines": r.unhealthy_lines,
                "memory_rss": r.memory.rss,
                "memory_trend": r.memory.trend.map(|t| t.direction.name()),
                "memory_trend_mb_min": r.memory.trend.map(|t| t.mb_per_min),
                "budget_state": r.memory.budget.name(),
                "memory_leak": r.memory.leak.as_ref().map(|n| n.message.as_str()),
            })).collect::<Vec<_>>(),
            "tunnel": s.tunnel.as_ref().map(|t| json!({
                "state": t.state, "local_port": t.local_port, "ssh_host": t.ssh_host,
            })),
        }),
        Err(reason) => json!({
            "running": false,
            "reason": reason,
            // Why the run that wrote this status file ended: `quit by user`, `signal SIGTERM from pid N`,
            // `panic: ...`. Null when it left no word (SIGKILL, a crash of the OS, never ran).
            "last_exit": crate::runtime::last_exit::read(root),
            "hint": NOT_RUNNING,
        }),
    };
    v["routes"] = routes_json(root);
    v["shares"] = json!(crate::share::live(root));
    let setup = std::fs::read_to_string(
        crate::runtime::log_dir(root).join(crate::runtime::deps::SETUP_STATUS),
    )
    .ok()
    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    .unwrap_or(Value::Null);
    v["setup"] = setup;
    v
}

/// The project's `routes:` (#881) as `{name, hostname, url, port}`: backends Atlas names but does not run, so they have
/// no state. Empty when the config cannot be read (the services part of the status says why).
fn routes_json(root: &Path) -> Value {
    let Ok((mut cfg, _)) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT) else {
        return json!([]);
    };
    crate::runtime::proxy::adopt(&mut cfg, root);
    let scope = cfg.address_scope();
    Value::Array(
        cfg.routes
            .iter()
            .map(|(name, port)| {
                let a = scope.address(name, Some(*port));
                json!({ "name": name, "hostname": a.hostname, "url": a.url, "port": port })
            })
            .collect(),
    )
}

pub(crate) fn status_tool(root: &Path) -> ToolResult {
    Ok(serde_json::to_string_pretty(&status_json(root)).unwrap_or_default())
}

/// `service: "audit"` (or the file's own name) selects the control audit trail.
fn is_audit(service: &str) -> bool {
    service == "audit" || service == crate::control::audit::AUDIT_LOG
}

/// The newest `keep` audit entries as readable lines (oldest first), only those matching
/// `matcher` when given.
fn audit_text(
    root: &Path,
    keep: usize,
    include_previous: bool,
    matcher: Option<&logs::Matcher>,
) -> String {
    let entries =
        crate::control::audit::read_recent(&root.join(".logs"), usize::MAX, include_previous);
    let rendered: Vec<String> = entries
        .iter()
        .map(crate::control::audit::AuditEntry::render)
        .filter(|l| matcher.is_none_or(|m| m.is_match(l)))
        .collect();
    let out = &rendered[rendered.len().saturating_sub(keep)..];
    if out.is_empty() {
        return "(no matching log lines)".into();
    }
    out.join("\n")
}

/// `atlas_metrics`: the RSS series `atlas dev` keeps for one service (`.logs/.tui-metrics.json`),
/// trimmed to the newest `last` samples, with the summary an agent compares before/after.
pub(crate) fn metrics_tool(root: &Path, args: &Value) -> ToolResult {
    let service = opt_str(args, "service")?.ok_or("missing required arg: service")?;
    let last = opt_u64(args, "last")?.map(|n| n.max(1) as usize);
    let path = crate::runtime::log_dir(root).join(crate::runtime::memory::METRICS_FILE);
    let text = std::fs::read_to_string(&path).map_err(|_| {
        format!("no metrics yet: {NOT_RUNNING} (it samples every 5 s once running)")
    })?;
    let file: Value =
        serde_json::from_str(&text).map_err(|e| format!("unreadable metrics file: {e}"))?;
    let Some(row) = file["services"].get(service) else {
        let known: Vec<&str> = file["services"]
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        return Err(format!(
            "unknown service '{service}'. Known services: {}",
            known.join(", ")
        ));
    };
    let all = row["samples"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let samples = &all[all.len().saturating_sub(last.unwrap_or(all.len()))..];
    let rss: Vec<u64> = samples.iter().filter_map(|p| p[1].as_u64()).collect();
    let state = status::live_snapshot(root)
        .ok()
        .and_then(|s| s.services.into_iter().find(|r| r.name == service))
        .map(|r| r.state);
    let v = json!({
        "service": service,
        // `false`: no live `atlas dev` owns this project; the series is what the last run left.
        "running": state.is_some(),
        "state": state,
        "updated_at": file["updated_at"],
        "interval_s": row["interval_s"],
        "samples": samples,
        "rss_bytes": rss.last(),
        "min_bytes": rss.iter().min(),
        "max_bytes": rss.iter().max(),
        "trend": row["memory_trend"],
        "trend_mb_per_min": row["memory_trend_mb_min"],
        "budget_state": row["budget_state"],
        "cycles": row["cycles"],
        "leak": row["memory_leak"],
    });
    Ok(serde_json::to_string_pretty(&v).unwrap_or_default())
}

pub(crate) fn logs_tool(root: &Path, args: &Value) -> ToolResult {
    let lines = opt_u64(args, "lines")?.map_or(logs::DEFAULT_TAIL, |n| {
        (n as usize).clamp(1, logs::MAX_TAIL)
    });
    let level = opt_str(args, "level")?.map(MinLevel::parse).transpose()?;
    if opt_str(args, "service")?.is_some_and(is_audit) {
        return Ok(audit_text(root, lines, false, None));
    }
    let opts = logs::TailOpts {
        service: opt_str(args, "service")?,
        lines,
        since_minutes: opt_u64(args, "since_minutes")?,
        level,
        now_secs: crate::runtime::clock::secs_of_day_now(),
    };
    let out = logs::tail(&root.join(".logs"), &opts)?;
    if out.is_empty() {
        return Ok("(no matching log lines)".into());
    }
    Ok(out
        .iter()
        .map(|l| l.render())
        .collect::<Vec<_>>()
        .join("\n"))
}

fn search_tool(root: &Path, args: &Value) -> ToolResult {
    let query = opt_str(args, "query")?.ok_or("missing required arg: query")?;
    let matcher = logs::Matcher::parse(query)?;
    if opt_str(args, "service")?.is_some_and(is_audit) {
        let limit = opt_u64(args, "limit")?.map_or(logs::DEFAULT_SEARCH_LIMIT, |n| {
            (n as usize).clamp(1, logs::MAX_SEARCH_LIMIT)
        });
        let previous = args
            .get("include_previous")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        return Ok(audit_text(root, limit, previous, Some(&matcher)));
    }
    let limit = opt_u64(args, "limit")?.map_or(logs::DEFAULT_SEARCH_LIMIT, |n| {
        (n as usize).clamp(1, logs::MAX_SEARCH_LIMIT)
    });
    let include_previous = args
        .get("include_previous")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let hits = logs::search(
        &root.join(".logs"),
        &matcher,
        opt_str(args, "service")?,
        limit,
        include_previous,
    )?;
    if hits.is_empty() {
        return Ok("(no matches)".into());
    }
    Ok(hits
        .iter()
        .map(|l| l.render())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The hygiene report as JSON (the same value `atlas doctor --hygiene --json` prints). The scan
/// reads every process's environment and sizes directory trees: off the async runtime.
async fn hygiene_tool() -> ToolResult {
    tokio::task::spawn_blocking(|| {
        hygiene_json(
            &atlas_core::hygiene::Registry::open(),
            &atlas_core::paths::atlas_home(),
        )
    })
    .await
    .map_err(|e| format!("hygiene scan failed: {e}"))?
}

fn hygiene_json(registry: &atlas_core::hygiene::Registry, base: &Path) -> ToolResult {
    serde_json::to_string_pretty(&atlas_core::hygiene::report(registry, base))
        .map_err(|e| e.to_string())
}

/// `atlas machine why --json`: machine-wide; reading the process table blocks.
async fn machine_why_tool() -> ToolResult {
    tokio::task::spawn_blocking(|| {
        serde_json::to_string_pretty(&atlas_core::machine::why()).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The heavy-job queue (`atlas machine queue status --json`): machine-wide, so it needs no project.
fn heavy_status_tool() -> ToolResult {
    let st = atlas_core::heavy::Dir::default_dir().status(atlas_core::heavy::slots());
    heavy_status_json(&st, &atlas_core::paths::atlas_home())
}

/// The queue, and `pressure_episode` while the computer is short of memory (`atlas hostd` says so).
fn heavy_status_json(st: &atlas_core::heavy::Status, atlas_home: &Path) -> ToolResult {
    let mut v = serde_json::to_value(st).map_err(|e| e.to_string())?;
    let dir = atlas_core::machine::recorder::dir(atlas_home);
    if let Some(on) = atlas_core::machine::episode::Current::read(&dir, atlas_core::heavy::now_ms())
    {
        v["pressure_episode"] = serde_json::json!({"since": on.since, "cause": on.cause});
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// `atlas_last_result` against a given store (the tool uses the machine-wide one).
fn last_result_in(cache: &atlas_core::taskcache::Cache, args: &Value) -> ToolResult {
    let name = opt_str(args, "name")?.ok_or("'name' is required")?;
    let project = opt_str(args, "project")?;
    let found = cache
        .last_result(name, project)
        .ok_or_else(|| format!("no cached or recorded run named '{name}' (run it with `atlas work run --cache --label {name} -- <cmd>`)"))?;
    serde_json::to_string_pretty(&found).map_err(|e| e.to_string())
}

/// `atlas_config_explain`: the resolved config with the source of every value.
pub(crate) fn explain_tool(root: &Path, args: &Value) -> ToolResult {
    let service = opt_str(args, "service")?;
    match crate::explain::explain(root, service) {
        Ok(v) => Ok(serde_json::to_string_pretty(&v).unwrap_or_default()),
        Err(crate::explain::ExplainError::Unknown { known }) => Err(format!(
            "unknown service '{}'. Known services: {}",
            service.unwrap_or_default(),
            known.join(", ")
        )),
        Err(crate::explain::ExplainError::Config(e)) => Err(e),
    }
}

/// `atlas_url`: one service's URL, live or configured.
pub(crate) fn url_tool(root: &Path, args: &Value) -> ToolResult {
    let service = opt_str(args, "service")?.ok_or("missing required arg: service")?;
    match status::service_url(root, service) {
        Ok(info) => Ok(serde_json::to_string_pretty(&info).unwrap_or_default()),
        Err(status::UrlError::Unknown { known }) => Err(format!(
            "unknown service '{service}'. Known services: {}",
            known.join(", ")
        )),
        Err(status::UrlError::Config(e)) => Err(e),
    }
}

/// `atlas_share` (#882): `atlas dev share <service> --detach --json` (or `--stop`), after the `agents:` policy, which denies
/// opening a share unless the project allows it. Closing one is always allowed: it only takes the service off the internet.
async fn share_tool(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    use crate::control::audit::{self, AuditEntry, Outcome};
    let service = opt_str(args, "service")?.ok_or("missing required arg: service")?;
    let stop = args.get("stop").and_then(Value::as_bool).unwrap_or(false);
    let record = |result, detail: Option<String>| {
        if caller.is_agent() {
            audit::record(
                &crate::runtime::log_dir(root),
                &AuditEntry::new(
                    caller,
                    atlas_config::SHARE_POLICY,
                    service,
                    args,
                    result,
                    detail,
                ),
            );
        }
    };
    if caller.is_agent() && !stop {
        // English: a program reads this.
        let (cfg, _) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT)
            .map_err(|e| format!("{e:#}"))?;
        if let atlas_config::Verdict::Denied(msg) =
            cfg.agents.decide(atlas_config::SHARE_POLICY, service, &[])
        {
            record(Outcome::Denied, Some(msg.clone()));
            return Err(msg);
        }
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args([
            "share",
            service,
            if stop { "--stop" } else { "--detach" },
            "--json",
            "--dir",
        ])
        .arg(root)
        .env(atlas_core::lang::ENV, atlas_core::lang::DEFAULT)
        .stdin(std::process::Stdio::null());
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("cannot run atlas: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        record(Outcome::Error, Some(err.clone()));
        return Err(err);
    }
    record(Outcome::Allowed, None);
    if stop {
        return Ok(json!({"service": service, "stopped": true}).to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub(crate) fn config_tool(root: &Path) -> ToolResult {
    // MCP is read by a program: a config error is English, whatever the display language.
    let (mut cfg, source) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT)
        .map_err(|e| format!("{e:#}"))?;
    crate::runtime::proxy::adopt(&mut cfg, root);
    let scope = cfg.address_scope();
    let mut names: Vec<&String> = cfg.services.keys().collect();
    names.sort();
    let services: Vec<Value> = names
        .into_iter()
        .map(|n| {
            let s = &cfg.services[n];
            json!({
                "name": n,
                "port": s.port,
                "hostname": scope.hostname(n),
                "url": scope.address(n, s.port).url,
                "depends_on": s
                    .deps()
                    .into_iter()
                    .map(|(d, c)| json!({"service": d, "condition": c.as_str()}))
                    .collect::<Vec<_>>(),
                "command": s.command,
                "enabled": s.is_enabled(),
            })
        })
        .collect();
    let actions: Vec<Value> = cfg
        .actions
        .iter()
        .map(|a| {
            json!({
                "key": a.key.to_string(),
                "label": a.label,
                "confirm": a.confirm,
                "pause_services": a.pause_services,
                "session": a.session,
            })
        })
        .collect();
    // `source`: "file" (atlas.yaml) or "detected" (no file; inferred from the project, `atlas init` saves it).
    let source = match source {
        atlas_config::ConfigSource::File(_) => "file",
        atlas_config::ConfigSource::Detected => "detected",
    };
    let v =
        json!({ "project": cfg.name, "source": source, "services": services, "actions": actions });
    Ok(serde_json::to_string_pretty(&v).unwrap_or_default())
}

async fn control_tool(root: &Path, cmd: &str, args: &Value, caller: &Caller) -> ToolResult {
    let resp = control::call_as(root, cmd, args.clone(), caller)
        .await
        .map_err(|e| {
            if e == control::NOT_RUNNING {
                NOT_RUNNING.into()
            } else {
                e
            }
        })?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "request failed".into()));
    }
    let mut data = resp.data.unwrap_or(Value::Null);
    if cmd == "restart_service"
        && let Some(service) = opt_str(args, "service")?
    {
        if args.get("wait").and_then(Value::as_bool).unwrap_or(false) {
            let wait_args = json!({"service": service, "timeout_s": args.get("timeout_s")});
            match wait_ready(root, &wait_args).await {
                Ok(ready) => data["ready"] = ready.into(),
                Err(e) => return Err(format!("restarted, but not ready: {e}")),
            }
        } else {
            data["next"] = format!(
                "restart is queued: atlas_wait_ready {{\"service\": \"{service}\"}} waits for it (or pass wait: true)"
            )
            .into();
        }
    }
    Ok(serde_json::to_string_pretty(&data).unwrap_or_default())
}

/// `atlas_start_service` for an agent that has no stack of its own yet (a crewmate in its task's work tree): a
/// running stack starts the service as the tool does; with none running, a runner is started that runs exactly
/// this service (`--no-deps`: what it needs is the caller's to start, one by one) and the others of the file stay
/// off, so the agent never starts more than it asked for. The project's `agents:` policy applies as for `atlas_up`.
pub async fn start_service_or_runner(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    let Some(service) = opt_str(args, "service")? else {
        return Err("atlas_start_service: 'service' is required".into());
    };
    match control_tool(root, "start_service", args, caller).await {
        Err(e) if e == NOT_RUNNING => {}
        other => return other,
    }
    if service.starts_with('-') {
        return Err(format!(
            "atlas_start_service: {service:?} is not a service name"
        ));
    }
    let started = start_stack(root, caller, &[service.to_string()], true).await?;
    let mut v = status_json(root);
    v["started"] = started.into();
    v["hint"] = format!(
        "{service} is starting: atlas_wait_ready {{\"service\": \"{service}\"}} waits for it"
    )
    .into();
    Ok(serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// `atlas_up`: make sure a runner owns this project and report its status.
///
/// A stack that already runs answers on its socket, so its own gate applies the `agents:`
/// policy and audits the call like any control tool. With nothing running there is no socket
/// and no gate: the policy is read from the file here, the runner is started as
/// `atlas dev --detach` (what Atlas Desktop and hostd do) and the call is audited once the new
/// run owns its audit file (it starts a fresh one).
async fn up_tool(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    let wait = args
        .get("wait_ready")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Reject a bad timeout before starting anything.
    opt_u64(args, "timeout_s")?;
    let started = match control::call_as(root, control::UP, json!({}), caller).await {
        Ok(resp) if resp.ok => false,
        Ok(resp) => return Err(resp.error.unwrap_or_else(|| "request failed".into())),
        Err(e) if e == control::NOT_RUNNING => start_stack(root, caller, &[], false).await?,
        Err(e) => return Err(e),
    };
    let mut v = status_json(root);
    v["started"] = started.into();
    if wait {
        match wait_ready(root, args).await {
            Ok(ready) => {
                // The status taken before the wait still shows `starting`.
                v = status_json(root);
                v["started"] = started.into();
                v["ready"] = ready.into();
            }
            Err(e) => {
                let verb = if started {
                    "started"
                } else {
                    "already running"
                };
                return Err(format!("atlas dev {verb}, but not ready: {e}"));
            }
        }
    } else if started {
        v["hint"] = "services are still starting: atlas_wait_ready waits for them".into();
    }
    Ok(serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// Start the runner for a project nothing runs for. `true` when this call started it, `false`
/// when another starter won the race and its runner is the one answering now.
async fn start_stack(
    root: &Path,
    caller: &Caller,
    services: &[String],
    no_deps: bool,
) -> Result<bool, String> {
    use crate::control::audit::{self, AuditEntry, Outcome};
    let log_dir = crate::runtime::log_dir(root);
    let record = |result, detail: Option<String>| {
        audit::record(
            &log_dir,
            &AuditEntry::new(caller, control::UP, "stack", &json!({}), result, detail),
        );
    };
    // English: a program reads this.
    let (cfg, _) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT)
        .map_err(|e| format!("{e:#}"))?;
    if caller.is_agent()
        && let atlas_config::Verdict::Denied(msg) = cfg.agents.decide(control::UP, "stack", &[])
    {
        record(Outcome::Denied, Some(msg.clone()));
        return Err(msg);
    }
    let started = match crate::runner::detach_cli_with(root, services, no_deps).await {
        Ok(()) => true,
        // Lost the race to another starter: its runner is up (or coming up), nothing to start.
        Err(_) if control::info(root).await.is_some() => false,
        Err(e) => {
            record(Outcome::Error, Some(e.clone()));
            return Err(e);
        }
    };
    // The socket answers before the first heartbeat: wait for the status a caller reads next.
    let deadline = tokio::time::Instant::now() + UP_HEARTBEAT;
    while status::live_snapshot(root).is_err() {
        if tokio::time::Instant::now() >= deadline {
            let e = format!(
                "atlas dev started but wrote no heartbeat in {}s: see .logs/runner.log",
                UP_HEARTBEAT.as_secs()
            );
            record(Outcome::Error, Some(e.clone()));
            return Err(e);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    record(Outcome::Allowed, None);
    Ok(started)
}

/// Pure readiness verdict over a status snapshot.
#[derive(Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    Failed(String),
    Waiting,
}

pub fn readiness(rows: &[status::ServiceRow], service: Option<&str>) -> Result<Readiness, String> {
    if let Some(name) = service
        && !rows.iter().any(|r| r.name == name)
    {
        return Err(format!(
            "unknown service '{name}'. Known services: {}",
            rows.iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let relevant = rows.iter().filter(|r| match service {
        Some(n) => r.name == n,
        // Waiting on everything ignores services that are intentionally not running.
        None => !matches!(
            r.state.parse(),
            Ok(ServiceState::Disabled | ServiceState::Suspended)
        ),
    });
    let mut waiting = false;
    for r in relevant {
        match r.state.parse() {
            Ok(ServiceState::Running) => {}
            Ok(ServiceState::Failed) => return Ok(Readiness::Failed(r.name.clone())),
            _ => waiting = true,
        }
    }
    Ok(if waiting {
        Readiness::Waiting
    } else {
        Readiness::Ready
    })
}

async fn wait_ready(root: &Path, args: &Value) -> ToolResult {
    let service = opt_str(args, "service")?;
    let timeout = opt_u64(args, "timeout_s")?
        .unwrap_or(DEFAULT_WAIT_SECS)
        .clamp(1, MAX_WAIT_SECS);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
    let started = tokio::time::Instant::now();
    loop {
        let snap = status::live_snapshot(root).map_err(|r| format!("{NOT_RUNNING} ({r})"))?;
        match readiness(&snap.services, service)? {
            // The 1s status heartbeat may still show the pre-restart "running";
            // don't trust a first-instant Ready — give the manager one write cycle.
            Readiness::Ready if started.elapsed() >= SETTLE_GRACE => {
                return Ok(format!(
                    "ready after {:.1}s\n{}",
                    started.elapsed().as_secs_f32(),
                    states_line(&snap.services)
                ));
            }
            Readiness::Failed(name) => {
                let mut msg = format!("service '{name}' failed\n{}", states_line(&snap.services));
                let tail = logs_tool(
                    root,
                    &json!({"service": name, "lines": 10, "level": "error"}),
                );
                if let Ok(lines) = tail {
                    msg.push_str(&format!("\n--- last errors ({name}) ---\n{lines}"));
                }
                return Err(msg);
            }
            _ => {}
        }
        if tokio::time::Instant::now() >= deadline {
            let why = blockers(&snap.services, service);
            return Err(format!(
                "timed out after {timeout}s waiting for readiness\n{}{}",
                states_line(&snap.services),
                if why.is_empty() {
                    String::new()
                } else {
                    format!("\n{why}")
                }
            ));
        }
        tokio::time::sleep(WAIT_POLL).await;
    }
}

fn states_line(rows: &[status::ServiceRow]) -> String {
    rows.iter()
        .map(|r| format!("{}={}", r.name, r.state))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why the services still being waited on are not ready: the failing probe's own message
/// for `degraded`, since-when plus the captured log tail for `unhealthy`. Empty when nothing
/// carries a reason.
pub fn blockers(rows: &[status::ServiceRow], service: Option<&str>) -> String {
    let mut out = Vec::new();
    for r in rows.iter().filter(|r| service.is_none_or(|n| r.name == n)) {
        match r.state.parse() {
            Ok(ServiceState::Degraded) => {
                let why = r
                    .probe_error
                    .as_deref()
                    .or(r.note.as_deref())
                    .unwrap_or("degraded");
                out.push(format!("{}: {why}", r.name));
            }
            Ok(ServiceState::Unhealthy) => {
                let secs = r
                    .unhealthy_since
                    .map_or(0, |t| crate::runtime::clock::now_secs().saturating_sub(t));
                let mut s = format!(
                    "{}: unhealthy for {secs}s ({} missed probes)",
                    r.name,
                    r.unhealthy_misses.unwrap_or(0)
                );
                if !r.unhealthy_lines.is_empty() {
                    s.push_str("; last output:");
                    for l in &r.unhealthy_lines {
                        s.push_str(&format!("\n    {l}"));
                    }
                }
                out.push(s);
            }
            _ => {}
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, state: &str) -> status::ServiceRow {
        status::ServiceRow {
            name: name.into(),
            state: state.into(),
            port: None,
            hostname: None,
            url: None,
            health: None,
            exit_code: None,
            restarts: 0,
            uptime_s: None,
            mem_mb: None,
            cpu: None,
            started_at: None,
            note: None,
            off: false,
            port_conflict: None,
            ready: None,
            probe_error: None,
            unhealthy_since: None,
            unhealthy_misses: None,
            unhealthy_lines: Vec::new(),
            memory: crate::runtime::manager::MemoryFacts::from_json(&Value::Null),
        }
    }

    #[test]
    fn readiness_all_running_is_ready_ignoring_disabled() {
        let rows = [
            row("a", "running"),
            row("b", "disabled"),
            row("c", "suspended"),
        ];
        assert_eq!(readiness(&rows, None).unwrap(), Readiness::Ready);
    }

    #[test]
    fn readiness_starting_waits_and_failed_fails_fast() {
        let rows = [row("a", "starting"), row("b", "failed")];
        assert_eq!(readiness(&rows, Some("a")).unwrap(), Readiness::Waiting);
        assert_eq!(
            readiness(&rows, None).unwrap(),
            Readiness::Failed("b".into())
        );
    }

    #[test]
    fn readiness_single_service_ignores_others_and_rejects_unknown() {
        let rows = [row("a", "running"), row("b", "failed")];
        assert_eq!(readiness(&rows, Some("a")).unwrap(), Readiness::Ready);
        assert!(readiness(&rows, Some("zzz")).unwrap_err().contains("a, b"));
    }

    #[test]
    fn readiness_targeted_disabled_service_keeps_waiting() {
        let rows = [row("a", "disabled")];
        assert_eq!(readiness(&rows, Some("a")).unwrap(), Readiness::Waiting);
    }

    #[test]
    fn catalogue_has_all_tools_with_object_schemas() {
        let c = catalogue();
        let names: Vec<&str> = c
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "atlas_status",
                "atlas_work_status",
                "atlas_metrics",
                "atlas_logs",
                "atlas_logs_search",
                "atlas_config",
                "atlas_url",
                "atlas_share",
                "atlas_config_explain",
                "atlas_up",
                "atlas_reload",
                "atlas_restart_service",
                "atlas_stop_service",
                "atlas_start_service",
                "atlas_run_action",
                "atlas_hygiene",
                "atlas_projects_tidy",
                "atlas_wait_ready",
                "atlas_machine_why",
                "atlas_heavy_status",
                "atlas_heavy_submit",
                "atlas_heavy_wait",
                "atlas_last_result",
                "atlas_affected",
                "atlas_estimate",
                "atlas_crew_dry_run",
                "atlas_chat_list",
                "atlas_chat_read",
                "atlas_chat_models",
                "atlas_chat_send",
                "atlas_chat_tell",
                "atlas_chat_queue",
                "atlas_chat_stop",
                "atlas_agents",
                "atlas_agent_send",
                "atlas_agent_ask",
                "atlas_agent_reply",
                "atlas_agent_inbox",
                "atlas_agent_read",
                "atlas_agent_start",
                "atlas_agent_wait",
                "atlas_agent_stop",
                "atlas_channels",
                "atlas_channel_read",
                "atlas_channel_send",
                "atlas_channel_create",
                "atlas_channel_leave"
            ]
        );
        for t in c.as_array().unwrap() {
            assert_eq!(t["inputSchema"]["type"], "object");
            assert!(t["description"].as_str().unwrap().len() > 40);
        }
    }

    // Regression guard for the class "the developer's own path got the agent policy": hostd runs
    // `tools::call` for Atlas Desktop on remote hosts, and that is the developer, never an agent.
    #[tokio::test]
    async fn call_is_the_developer_and_call_with_an_agent_is_denied_by_the_same_policy() {
        let d = tempfile::TempDir::new().unwrap();
        let cfg: atlas_config::ProjectConfig = serde_norway::from_str(
            "name: p\nservices:\n  api: { command: x }\nagents: { control: deny }\n",
        )
        .unwrap();
        let (_server, mut rx) =
            control::ControlServer::bind(d.path(), control::Guard::new(&cfg, d.path())).unwrap();
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let _ = req
                    .reply
                    .send(control::ControlResponse::ok(json!({"queued": true})));
            }
        });
        let args = json!({"service": "api"});
        let human = call(d.path(), "atlas_restart_service", &args).await;
        assert!(human.is_ok(), "{human:?}");
        let agent = call_with(
            d.path(),
            "atlas_restart_service",
            &args,
            &Caller::agent(Some("omp".into()), None),
        )
        .await
        .unwrap_err();
        assert!(
            agent.contains("denies agents restart_service on api"),
            "{agent}"
        );
    }

    // #882: a public share is opt-in. A project with no `agents:` block lets an agent restart services, but
    // `atlas_share` is refused before any tunnel starts, and the refusal is in the audit trail.
    #[tokio::test]
    async fn an_agent_may_not_share_a_service_unless_the_project_allows_it() {
        let d = tempfile::TempDir::new().unwrap();
        std::fs::write(
            d.path().join("atlas.yaml"),
            "name: p\nservices:\n  web: { command: x, port: 4100 }\n",
        )
        .unwrap();
        let err = call_with(
            d.path(),
            "atlas_share",
            &json!({"service": "web"}),
            &Caller::agent(Some("omp".into()), None),
        )
        .await
        .unwrap_err();
        assert!(err.contains("denies agents share on web"), "{err}");
        let audit = std::fs::read_to_string(d.path().join(".logs/atlas-audit.log")).unwrap();
        assert!(
            audit.contains("\"tool\":\"share\"") && audit.contains("\"result\":\"denied\""),
            "{audit}"
        );
    }

    #[tokio::test]
    async fn control_tools_report_not_running_without_socket() {
        let d = tempfile::TempDir::new().unwrap();
        for (tool, args) in [
            ("atlas_restart_service", json!({"service": "api"})),
            ("atlas_stop_service", json!({"service": "api"})),
            ("atlas_start_service", json!({"service": "api"})),
            ("atlas_run_action", json!({"action": "m"})),
        ] {
            let e = call(d.path(), tool, &args).await.unwrap_err();
            assert_eq!(e, NOT_RUNNING, "{tool}");
        }
        let e = call(d.path(), "atlas_wait_ready", &json!({}))
            .await
            .unwrap_err();
        assert!(e.starts_with(NOT_RUNNING), "{e}");
    }

    #[tokio::test]
    async fn status_without_atlas_reports_not_running_not_error() {
        let d = tempfile::TempDir::new().unwrap();
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["running"], false);
        assert!(v["hint"].as_str().unwrap().contains("not running"));
    }

    /// #838 item 6: after the runner is gone `atlas_status` says why. The status file is produced by the real
    /// manager and the cause by the real writer, then read through the tool.
    #[tokio::test]
    async fn status_of_a_stopped_run_carries_last_exit() {
        let d = tempfile::TempDir::new().unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut m = crate::runtime::ServiceManager::new(
            d.path().to_path_buf(),
            &atlas_config::ProjectConfig {
                name: "t".into(),
                ..Default::default()
            },
            tx,
        );
        m.check_health().await; // the heartbeat writes .logs/.tui-status.json
        let live = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let live: Value = serde_json::from_str(&live).unwrap();
        assert_eq!(live["running"], true, "{live}");
        assert!(
            live.get("last_exit").is_none(),
            "a live run has no last exit: {live}"
        );

        // The run ends: record the cause and let the process "die" (a pid that is not alive).
        crate::runtime::last_exit::record(m.log_dir(), "signal SIGTERM from pid 4182");
        let path = d.path().join(".logs/.tui-status.json");
        let mut file: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        file["pid"] = json!(999_999);
        std::fs::write(&path, file.to_string()).unwrap();
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["running"], false);
        assert_eq!(v["last_exit"], "signal SIGTERM from pid 4182", "{v}");
        assert!(v["reason"].as_str().unwrap().contains("not alive"), "{v}");
    }

    #[tokio::test]
    async fn status_without_any_run_has_a_null_last_exit() {
        let d = tempfile::TempDir::new().unwrap();
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert!(v["last_exit"].is_null(), "{v}");
    }

    #[test]
    fn status_lists_the_projects_routes_run_or_no_run() {
        // #881: `atlas_status` lists the project's `routes:` with their names and URLs, run or no run.
        let routed = tempfile::TempDir::new().unwrap();
        std::fs::write(
            routed.path().join("atlas.yaml"),
            "name: shop\nservices:\n  api: { command: a, port: 3001 }\nroutes:\n  mailpit: 8025\n",
        )
        .unwrap();
        let status: Value = serde_json::from_str(&status_tool(routed.path()).unwrap()).unwrap();
        assert_eq!(
            status["routes"],
            json!([{ "name": "mailpit", "hostname": "mailpit.shop.localhost", "url": "http://localhost:8025", "port": 8025 }])
        );
    }

    #[tokio::test]
    async fn logs_tool_validates_args() {
        let d = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(d.path().join(".logs")).unwrap();
        std::fs::write(d.path().join(".logs/api.log"), "10:00:00 [stdout] hi\n").unwrap();
        assert!(
            call(d.path(), "atlas_logs", &json!({"level": "loud"}))
                .await
                .is_err()
        );
        assert!(
            call(d.path(), "atlas_logs", &json!({"lines": "x"}))
                .await
                .is_err()
        );
        let ok = call(d.path(), "atlas_logs", &json!({"service": "api"}))
            .await
            .unwrap();
        assert_eq!(ok, "[api:1] 10:00:00 [stdout] hi");
        assert!(
            call(d.path(), "atlas_logs_search", &json!({}))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn config_tool_lists_services_and_actions() {
        let d = tempfile::TempDir::new().unwrap();
        std::fs::write(
            d.path().join("atlas.yaml"),
            "name: demo\nservices:\n  api: { command: 'x', port: 3000 }\nactions:\n  - { key: x, label: Migrate, command: 'true', confirm: 'sure?' }\n",
        )
        .unwrap();
        let out = call(d.path(), "atlas_config", &json!({})).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["project"], "demo");
        assert_eq!(v["services"][0]["port"], 3000);
        assert_eq!(v["actions"][0]["confirm"], "sure?");
    }

    #[tokio::test]
    async fn status_includes_setup_state_when_present() {
        let d = tempfile::TempDir::new().unwrap();
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        assert!(serde_json::from_str::<Value>(&out).unwrap()["setup"].is_null());
        std::fs::create_dir_all(d.path().join(".logs")).unwrap();
        std::fs::write(
            d.path().join(".logs/setup.json"),
            r#"{"state":"failed","command":"x","started_at":1,"finished_at":1,"reason":"exit 3: boom"}"#,
        )
        .unwrap();
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["setup"]["reason"], "exit 3: boom");
    }

    // ── readiness / degraded / unhealthy ────────────────────────────────

    /// A real manager writes the status file; the MCP tools read it back. No hand-written
    /// JSON on either side of the contract.
    fn real_status(
        dir: &Path,
        ready: Option<atlas_config::ReadyProbe>,
        set: impl FnOnce(&mut crate::runtime::ServiceManager),
    ) {
        let cfg = atlas_config::ProjectConfig {
            name: "t".into(),
            services: std::collections::HashMap::from([(
                "api".to_string(),
                atlas_config::ServiceDef {
                    command: Some("sleep 30".into()),
                    port: Some(3000),
                    ready,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut m = crate::runtime::ServiceManager::new(dir.to_path_buf(), &cfg, tx);
        set(&mut m);
        m.write_status_file();
    }

    fn http_ready() -> Option<atlas_config::ReadyProbe> {
        Some(atlas_config::ReadyProbe {
            http: Some("/ready".into()),
            status: None,
            command: None,
            timeout: None,
        })
    }

    /// Incident #136 through the real producer: degraded + probe error reach `atlas_status`.
    #[tokio::test]
    async fn atlas_status_reports_degraded_with_the_probe_error_and_ready_column() {
        let d = tempfile::TempDir::new().unwrap();
        real_status(d.path(), http_ready(), |m| {
            let svc = m.services.get_mut("api").unwrap();
            svc.probes.ready_error = Some("GET /ready → 500".into());
            svc.probes.degraded = Some(crate::runtime::note::Note::new(
                "probe.ready_failed",
                json!({"error": "GET /ready → 500"}),
            ));
            m.set_state_if_changed("api", ServiceState::Degraded);
        });
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        let api = &v["services"][0];
        assert_eq!(api["state"], "degraded");
        assert_eq!(api["ready"], false);
        assert!(
            api["probe_error"]
                .as_str()
                .unwrap()
                .contains("GET /ready → 500"),
            "{api}"
        );
        assert!(api["unhealthy_since"].is_null());
    }

    #[tokio::test]
    async fn atlas_status_reports_unhealthy_with_since_and_log_lines() {
        let d = tempfile::TempDir::new().unwrap();
        real_status(d.path(), None, |m| {
            let svc = m.services.get_mut("api").unwrap();
            svc.probes.unhealthy = Some(crate::runtime::manager::test_unhealthy(
                3,
                &["booting", "GET /slow 9000ms"],
            ));
            m.set_state_if_changed("api", ServiceState::Unhealthy);
        });
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        let api = &v["services"][0];
        assert_eq!(api["state"], "unhealthy");
        assert_eq!(api["unhealthy_misses"], 3);
        assert!(api["unhealthy_since"].as_u64().unwrap() > 0);
        assert_eq!(api["unhealthy_lines"][1], "GET /slow 9000ms");
        assert!(
            api["ready"].is_null(),
            "no ready probe configured → null, not false"
        );
    }

    /// A service without `ready` serializes the new keys as null: consumers can rely on them.
    #[tokio::test]
    async fn atlas_status_without_a_ready_probe_has_null_probe_keys() {
        let d = tempfile::TempDir::new().unwrap();
        real_status(d.path(), None, |m| {
            m.set_state_if_changed("api", ServiceState::Running)
        });
        let out = call(d.path(), "atlas_status", &json!({})).await.unwrap();
        let api = &serde_json::from_str::<Value>(&out).unwrap()["services"][0];
        assert_eq!(api["state"], "running");
        for k in [
            "ready",
            "probe_error",
            "unhealthy_since",
            "unhealthy_misses",
        ] {
            assert!(api[k].is_null(), "{k}: {api}");
        }
    }

    #[test]
    fn readiness_waits_on_degraded_and_unhealthy_instead_of_declaring_ready() {
        for state in ["degraded", "unhealthy"] {
            let rows = [row("api", state), row("db", "running")];
            assert_eq!(
                readiness(&rows, None).unwrap(),
                Readiness::Waiting,
                "{state}"
            );
            assert_eq!(
                readiness(&rows, Some("api")).unwrap(),
                Readiness::Waiting,
                "{state}"
            );
            assert_eq!(readiness(&rows, Some("db")).unwrap(), Readiness::Ready);
        }
    }

    #[test]
    fn blockers_name_the_failing_probe_and_the_hang_context() {
        let mut api = row("api", "degraded");
        api.probe_error = Some("ready probe failed: GET /ready → 500".into());
        let mut web = row("web", "unhealthy");
        web.unhealthy_since = Some(crate::runtime::clock::now_secs() - 12);
        web.unhealthy_misses = Some(3);
        web.unhealthy_lines = vec!["render queue: 412 pending".into()];
        let rows = [api, web, row("db", "running")];
        let out = blockers(&rows, None);
        assert!(
            out.contains("api: ready probe failed: GET /ready → 500"),
            "{out}"
        );
        assert!(
            out.contains("web: unhealthy for 12s") && out.contains("3 missed probes"),
            "{out}"
        );
        assert!(out.contains("render queue: 412 pending"), "{out}");
        assert!(
            !out.contains("db"),
            "healthy services are not blockers: {out}"
        );
        assert!(
            blockers(&rows, Some("web")).contains("web:")
                && !blockers(&rows, Some("web")).contains("api:")
        );
    }

    /// `atlas_wait_ready` against a real status file that stays degraded: it must not
    /// succeed, and on timeout it returns the failing probe's message.
    #[tokio::test]
    async fn wait_ready_times_out_on_degraded_with_the_probe_message() {
        let d = tempfile::TempDir::new().unwrap();
        real_status(d.path(), http_ready(), |m| {
            let svc = m.services.get_mut("api").unwrap();
            svc.probes.ready_error = Some("GET /ready → 500".into());
            svc.probes.degraded = Some(crate::runtime::note::Note::new(
                "probe.ready_failed",
                json!({"error": "GET /ready → 500"}),
            ));
            m.set_state_if_changed("api", ServiceState::Degraded);
        });
        let err = call(
            d.path(),
            "atlas_wait_ready",
            &json!({"service": "api", "timeout_s": 1}),
        )
        .await
        .unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(err.contains("api=degraded"), "{err}");
        assert!(
            err.contains("ready probe failed: GET /ready → 500"),
            "{err}"
        );
    }

    /// The same wait succeeds once the service is `running` (its `ready` passes).
    #[tokio::test]
    async fn wait_ready_succeeds_when_ready_passes() {
        let d = tempfile::TempDir::new().unwrap();
        real_status(d.path(), http_ready(), |m| {
            m.set_state_if_changed("api", ServiceState::Running);
        });
        let ok = call(
            d.path(),
            "atlas_wait_ready",
            &json!({"service": "api", "timeout_s": 5}),
        )
        .await
        .unwrap();
        assert!(ok.starts_with("ready after"), "{ok}");
    }
    /// `atlas_hygiene` serializes the real `Report` (the one the CLI and the desktop read) and,
    /// being look-only, leaves the orphan it names running.
    #[cfg(unix)]
    #[test]
    fn hygiene_tool_names_a_real_orphan_and_kills_nothing() {
        use atlas_core::hygiene::{Kind, Owner, Registry, Root};
        let d = tempfile::TempDir::new().unwrap();
        let reg = Registry::at(d.path());
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let start = atlas_core::procs::start_time(child.id()).unwrap();
        reg.add_root(Root {
            session: "dead-session".into(),
            owner: Owner {
                pid: 0x7fff_fff0,
                start: 42,
            },
            pid: child.id(),
            start,
            kind: Kind::Agent,
            label: "agent".into(),
            project: None,
            started_at: 1,
        })
        .unwrap();
        let v: Value = serde_json::from_str(&hygiene_json(&reg, d.path()).unwrap()).unwrap();
        let pids: Vec<u64> = v["orphans"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["pid"].as_u64().unwrap())
            .collect();
        assert!(pids.contains(&u64::from(child.id())), "{v}");
        for k in ["live", "projects", "dirs", "freeable"] {
            assert!(v.get(k).is_some(), "missing {k}: {v}");
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "a report must not kill"
        );
        let _ = child.kill();
        let _ = child.wait();
    }

    // The tool `atlas_last_result` answers from what the real cache recorded: the contract is the
    // serialized `LastResult`, never a hand-written payload. Guards issue #126.
    #[test]
    fn last_result_reports_the_last_outcome_with_hit_exit_duration_and_log_tail() {
        use atlas_core::taskcache::{Cache, Chunk, Run, Spec, Stream};
        let d = tempfile::TempDir::new().unwrap();
        let cache = Cache::at(d.path().join("store"), 64 << 20);
        let spec = Spec {
            cwd: d.path().to_path_buf(),
            argv: vec!["true".into()],
            inputs: vec!["nothing-matches".into()],
            outputs: vec![],
            env: vec![],
            tools: vec![],
        };
        let key = spec.key().unwrap();
        let run = Run {
            project: "demo".into(),
            label: "test".into(),
            command: "cargo test".into(),
            exit: 0,
            duration_ms: 4200,
            log: vec![Chunk {
                stream: Stream::Stdout,
                bytes: b"all green\n".to_vec(),
            }],
        };
        assert!(last_result_in(&cache, &json!({"name": "test"})).is_err());

        cache.record(&key, &spec, &run).unwrap();
        let miss: Value =
            serde_json::from_str(&last_result_in(&cache, &json!({"name": "test"})).unwrap())
                .unwrap();
        assert_eq!(miss["hit"], false);
        assert_eq!(miss["exit"], 0);
        assert_eq!(miss["duration_ms"], 4200);
        assert_eq!(miss["command"], "cargo test");
        assert_eq!(miss["log_tail"], "all green\n");
        assert!(miss["at"].as_u64().unwrap() > 0);

        let entry = cache.lookup(&key).unwrap();
        cache.note_hit(&entry, &key);
        // Found by the command line as well as the label.
        let hit: Value =
            serde_json::from_str(&last_result_in(&cache, &json!({"name": "cargo test"})).unwrap())
                .unwrap();
        assert_eq!(hit["hit"], true);
        assert_eq!(hit["saved_ms"], 4200);
        assert_eq!(hit["key"], key.as_str());
    }

    #[test]
    fn last_result_filters_by_project_and_rejects_a_missing_name() {
        use atlas_core::taskcache::Cache;
        let d = tempfile::TempDir::new().unwrap();
        let cache = Cache::at(d.path().join("store"), 1 << 20);
        let e = last_result_in(&cache, &json!({})).unwrap_err();
        assert!(e.contains("name"), "{e}");
        let e = last_result_in(&cache, &json!({"name": "x", "project": 3})).unwrap_err();
        assert!(e.contains("project"), "{e}");
    }

    #[test]
    fn heavy_status_says_an_episode_is_on_and_its_cause_and_nothing_when_it_is_not() {
        use atlas_core::machine::episode::{Cause, Current};
        let home = tempfile::tempdir().unwrap();
        let st = atlas_core::heavy::Dir::new(home.path().join("heavy")).status(2);
        let status = || -> Value {
            serde_json::from_str(&heavy_status_json(&st, home.path()).unwrap()).unwrap()
        };
        assert_eq!(status().get("pressure_episode"), None);
        let now = atlas_core::heavy::now_ms();
        let cause = Cause {
            name: "omp".into(),
            project: None,
            session: None,
            mem: 7,
        };
        let on = Current {
            since: now,
            beat: now,
            cause: Some(cause),
        };
        on.write(&atlas_core::machine::recorder::dir(home.path()))
            .unwrap();
        assert_eq!(status()["pressure_episode"]["cause"]["name"], "omp");
        assert_eq!(status()["pressure_episode"]["since"], now);
    }
}
