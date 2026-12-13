# Hook task binding: a hook call is the task that makes it

Design note for [#951](https://github.com/codeatlasdev/atlas/issues/951), follow-up of [#694](https://github.com/codeatlasdev/atlas/issues/694) / PR #947 (security review F4), milestone `1.5.0-alpha.29`. It touches R16 (isolation, [recommended-architecture.md](recommended-architecture.md)) and answers open questions Q55 to Q58 ([open-questions.md](open-questions.md)). Same seven fields as every recommendation in this folder.

## Decision

- **The caller is identified by the kernel, not by a secret.** For an isolated crewmate, hostd asks the spawn helper which task the process on the other end of a hook connection works for. The helper knows: it started that task's agent and labelled it (`SpawnReq.task`); a process belongs to the task whose live agent it **descends from** (its parent chain reaches that agent). A hook request is served only when the pane key in its body names that task.
- **No new token, no new transport.** The hook port, the crewmate's token, `ATLAS_PANE_KEY`, `hook-endpoint.env`, the omp approval extension, the MCP server and `atlas hook` stay as they are. Nothing in an engine's hook configuration changes, so nothing has to be migrated or re-registered.
- **An ended task has no live agent**, so what it left behind (its parent died, init adopted it) descends from nothing and is refused without any revocation step, whether the leftover keeps the old pane key or forges a sibling's.
- **Everywhere, hostd also refuses a pane whose task is not live** (`Running` or `WaitingAction`). That part needs no kernel and holds on every platform.
- **Honest limit.** The binding trusts any process that descends from a task's agent, and the tasks of one crewmate share one Linux user, one clone and one home. So a sibling that can make the victim's task run its code *becomes* that task: by `ptrace` (Yama `ptrace_scope >= 1` stops it; Ubuntu 24.04's default, VM 110 reports `1`; `atlas crew status` reports the value), and, with no ptrace at all, by writing a file the task executes: the clone's shared `.git/config` (`core.fsmonitor`) and `.git/hooks/` (concurrent tasks are worktrees of one repository), shell rc files and tool directories in the shared home. Yama is therefore not the only limit. What closes it is a per-task write sandbox applied by the helper to each task's processes (Landlock, no privilege needed; [#1004](https://github.com/codeatlasdev/atlas/issues/1004)), or one Linux user per task, which this note rejects as too costly (below). Until #1004 the binding stops forging a sibling's pane key and an ended task's leftovers, not a sibling that plants code.

## The problem, exactly

One crewmate, one Linux user (`atlas-cm-<slug>`), one hook token (`<crewmate dir>/hook-token`), and up to 8 concurrent tasks (`concurrency`, docs/crew.md). `agents/hook_auth.rs` allows a crewmate token to call its own routes and to post events for panes of its own id; the task part of the pane key (`crew:<id>:<task>`) is text the caller writes. `hook_server::task_of_pane` only checks that the task exists in the store. Consequences:

1. **A live sibling.** Task A (say it read an untrusted issue) calls `capture`, `dev`, `gate`, `set_ui`, `git_credential`, `ask` or a `/hook/<agent>/decision` as task B, and gets B's grants: B's work tree for `dev`, B's approval mode and standing grants for the decision, B's `ask`, B's token for git.
2. **An ended task's leftover.** A background job or detached shell of a finished task still holds the token and posts with that task's key, to routes that act on a task that no longer runs.
3. **#947 closed only `delegate`**: a delegation inherits the worst of the crewmate's running tasks, so forging a pane gains nothing there. Every other route stays ambiguous.

What the attacker has, same uid as the victim: the token of the crewmate (it is in its own environment and in `crew-runtime/hook-endpoint.env`, group-readable), every sibling's `/proc/<pid>/environ` (`ProtectProc=invisible` hides other *users'* processes only), the task ids (`my_tasks`, the work-tree names under `tasks/`), and a loopback connection to the hook port (the egress chain allows exactly that port). What it does not have, with Yama `ptrace_scope >= 1`: `PTRACE_ATTACH` or `/proc/<pid>/mem` on a process that is not its descendant. Reading `environ` needs only `PTRACE_MODE_READ`, which Yama does not restrict.

## Exists

- `hook_auth::authorize` (pure): route allow-list `AGENT_ROUTES`, own id only, pane key must be of the crewmate. `scrub` drops `session_file`.
- `Ctx::hook_endpoint` / `store::hooktoken`: one token per isolated crewmate, never the global one.
- The helper (`crew/spawn`): a root process that numbers every session it starts (`Entry { pid, state }`, `Running` / `Exited`), makes each its own session (`setsid`, so session id = leader pid), signals the process group, answers `Wait`, `Cwd`, `Reap`. It has `CAP_SYS_PTRACE` for exactly this kind of reading of other users' `/proc`, `ProtectProc=invisible` for the agents, and `SO_PEERCRED` on its own socket (`spawn/peer.rs`). Read on VM 110 (read-only): kernel 6.8, `kernel.yama.ptrace_scope = 1`, and `/proc/net/tcp` lists `uid` and socket `inode` of every connection to an unprivileged login. A process's `fd` directory is readable only with ptrace-read access to it, which hostd (the crew user) has not for another user's process and the helper has (`CAP_SYS_PTRACE`) [INFERENCE from the kernel's rule and the helper's capability set; the implementation test proves it on the server].
- `launch::Session` and `pty::Session` end a turn's process group when the turn ends (`SIGKILL` to the session). A process that left the group with `setsid` survives it, which is why killing alone does not close the gap.
- hostd accepts the hook connection as a `TcpStream` from `accept()`, whose peer address it currently discards.

## Missing

- The helper does not know which task a session is for, and cannot say who is on a hook connection.
- `Request::Spawn` has no task; neither `launch::wire_req` nor `pty::spawn_isolated` passes one.
- `hook_server` does not bind the claimed pane to the peer. `task_of_pane` does not ask whether the task is live.
- No status line says whether the binding is active (helper too old, Yama off).

## Why

[#947](https://github.com/codeatlasdev/atlas/pull/947)'s taint rules (depth, chain, restrictions of the worst running task) are the reason tasks of one crewmate are different trust contexts: one reads untrusted text, another holds approvals. If the pane key can be chosen, every per-task rule (grants of `crew::approval`, the work tree of `dev`, the profile of `gate`, the credential of `git_credential`) is advisory. The fix has to be something a task cannot read from a sibling, and it must not break any agent already configured.

## Options considered

| Option | Sibling (live) | Ended-task leftover | Cost and breakage | Verdict |
|---|---|---|---|---|
| **Per-task token, revoked at task end** | Open: the token is in the sibling's `/proc/<pid>/environ` (same uid) and in the `argv`/env the agent passes to its tools. Whoever can read the token is the task. | Closed | Token per task in the store; the shared `hook-endpoint.env` (read on every event by `atlas hook`) cannot hold it, so every client must take it from the environment first; the omp extension file embeds the crewmate's token; running agents of an old hostd keep a token that dies with the upgrade. | Rejected alone; also redundant once the binding exists (a task with no live session is already refused). |
| **Peer of the loopback connection → task** (chosen) | Closed (a sibling's process descends from another agent) | Closed | One helper op, one optional spawn field, no client change. Needs Linux and the helper, i.e. exactly the isolated case. | **Chosen.** |
| Per-task unix socket, path reachable only by the task's tree | Same-uid file permissions cannot separate siblings. It needs a mount namespace per task (`CAP_SYS_ADMIN` in a root helper whose bounding set is deliberately small, `ProtectSystem=strict` inheritance), and `SO_PEERCRED` still names a pid that has to be mapped to a task. | Closed once the socket dies | Every client changes transport: `atlas hook`, `atlas mcp`, the omp extension (Bun's `fetch({unix})`), `atlas crew git-credential`, the opencode plugin, all hook configs already registered on servers. Egress today allows exactly one TCP port, and that is what old configs use. | Rejected as the mechanism; its `SO_PEERCRED` pid fits the same helper op (below) if #968 moves the transport. |
| Kill the task's process group (cgroup) at task end | Open | Closed for everything that stays in the group (`setsid` and double fork escape the group; a per-task cgroup would not escape, `cgroup.kill`, Linux 5.14) | The helper already kills the group at turn end; a per-task cgroup means a leaf per task below `cm-<slug>`, which makes `cm-<slug>` an inner node: the memory cap, `memory.oom.group` and the OOM attribution of #296/#807/#710 are rewritten. | Kept as it is (hygiene). The per-task cgroup is the better *identity* than the session id and is the upgrade path with R13 (#710), see Q56. |
| Peer port → pid by `/proc/net/tcp` in hostd | Closed in principle | Closed | hostd is the crew user: it reads the table (uid, inode) but cannot read the `fd` directory of another user's process, so it cannot map an inode to a pid. Only the helper can. | Same mechanism as the chosen one, with the work placed where the privilege is. |
| One Linux user per task | Closed (different uid, `ProtectProc=invisible`) | Closed (`Reap` of that user) | `useradd` per task (about 900 system uids on the machine), the work tree, home, agent sign-ins and memory are per crewmate and are shared by the tasks on purpose (`concurrency` shares one clone through worktrees), egress chain per user, the cgroup leaf per user. | Rejected: it redefines what a crewmate is. |

## Chosen design

### The helper learns a task per agent

`SpawnReq` gains `task: Option<String>` (`#[serde(default)]`, absent from an older hostd). The helper validates it (one plain name, `[A-Za-z0-9._-]{1,64}`; it is never a path) and records `{pid, start time, user, task}` of the process it spawned. `launch::wire_req` and `pty::spawn_isolated` fill it from `ATLAS_PANE_KEY` of the spawn's environment (`pane::task_of_env`). Spawns that belong to no task (an engine's login terminal, `Git`) carry none and can never hold a bound call.

### The helper answers who is on a connection

`Request::PeerTask { peer, local }` (the two ends of the accepted TCP connection as hostd sees it) and `Response::PeerTask { user, holders, tasks }`. hostd sends it only to a helper whose `Version` reply lists `peer_task` in `caps`:

1. Take the row of the TCP table whose local address is `peer` and remote address `local`: the **uid** and the socket **inode**. It is read through `/proc/<pid>/net/tcp` of each live agent's network namespace, then the helper's own: the same table today, and the right one if the crewmate gets a network namespace (#968). The helper's own is what finds the connection of a leftover whose task has ended (no live agent is left to read it through).
2. The processes whose real uid (`Uid:` of `/proc/<pid>/status`, not the owner of `/proc/<pid>`, which a process that clears its dumpable flag changes to root's) is that uid and that hold the inode in `/proc/<pid>/fd` are the **holders**.
3. For each holder, walk its parent chain (`/proc/<pid>/stat`, at most 64 levels). It belongs to the task whose recorded agent it meets (same pid **and** same start time, not a zombie). A chain that reaches init without meeting one (the parent died and init adopted it, or the process is no task's) belongs to no task.
4. The answer is the holders' count, the user and the distinct tasks. Descent, not session or process group, because the engines do not agree (see Risks).


The connection stays open while hostd waits (the clients send `Connection: close` after the reply), so the 4-tuple names one socket for the whole lookup. The scan is bounded: the processes of one user, `fd` directories only. Acceptance fixes a budget (Q58).

A request whose task ended is refused with no extra step: the agent is gone (or a zombie), so nothing descends from it. A helper restart forgets its table (`KillMode=process` keeps the agents), so the helper writes `{pid, start time, user, task}` of each agent to `/var/lib/atlas-cm/.sessions` (root, 0600, temp file renamed over it), prunes entries whose process ended or whose crewmate was reaped, and reloads the ones whose pid still has the same start time. A file it cannot read is ignored and reported in its `Version` reply (`warnings`), which hostd audits (`hook_binding_warning`); the tasks it described are refused until their next turn.

### hostd refuses the rest

`hook_auth` gets two pure functions, `claim_of(id, body) -> Claim` (the task part of the pane key, `None` for a request with no pane, `Malformed` for a key that is not of this crewmate or names no plain task) and `bind(user, claim, holders, tasks) -> Result<(), Refusal>`, so every refusal is a test without a socket. The helper reads only the crewmate's own agents (`PeerTask` carries its user), so the "another crewmate" row is answered as no live task:

| `peer.user` | `peer.tasks` | claim (the task in the pane key, when the route has one) | verdict |
|---|---|---|---|
| not the crewmate's user | any | any | Forbidden (also stops crewmate X using the token of crewmate Y; with the user passed to the helper this is `no_live_task`) |
| the crewmate's | `[t]` | `t` | Allow |
| the crewmate's | `[t]` | another task | Forbidden: sibling impersonation |
| the crewmate's | `[]` | any | Forbidden: nothing live, an ended task's leftover |
| the crewmate's | two or more | any | Forbidden: a socket shared across tasks is nobody's |
| the crewmate's | non-empty | none (a route with no pane, `my_tasks`, `set_profile`) | Allow when it is non-empty: still a live task of this crewmate |

`serve()` keeps the peer address from `accept()` and, for `Caller::Crewmate` of an isolated crewmate, asks the helper after `authorize` passed and before the route runs. The `Global` token (desktop, hostd's own agents, a terminal's `atlas hook`) is untouched. The request body is parsed once (a crewmate's body that is not one JSON object is refused: no claim to compare, F1 of the security review), and every route reads that same value. A helper that cannot be reached, answers an error, goes over a flood budget (table rows, descriptors) or is busy for longer than a few retries is `403` with the reason audited (`hook_refused`; the omp extension blocks the call, `atlas hook` falls back to the ask mode). A lookup that runs out of its 250 ms by less than another 250 ms is the machine's load, not a flood: the helper answers it `Slow` and hostd asks again, at most 8 times and for 2 s in all, then refuses with its own audit reason `helper_slow` (a full helper stays `helper_busy`); one that ran further past its budget, and the row and descriptor budgets, stay errors (a read of `/proc` took 300 ms on a loaded runner, and a task whose `agent_end` was refused for it ended `failed: agent exited (code 0)` with its work done). Whether the helper can bind at all is decided by the `caps` of its `Version` reply, never by an error text: without `peer_task` hostd serves as today and audits `crew.hook_binding.off` once per run, and `atlas crew status` prints it. After an error from the helper hostd asks for its capabilities again, so a helper replaced by an older one is not refused for ever.

On every platform `task_of_pane` also requires the task to be `Running` or `WaitingAction`, which closes an ended task's pane key even where the kernel cannot bind (a resumed task is `Running` again before its agent exists).

## Platforms

- **Linux with isolation** (the only place crewmates run as separate users): the design above. The 5.14+ kernel gives `cgroup.kill` and `SO_PEERPIDFD` (6.5) if the identity moves to a cgroup or to unix sockets (Q56).
- **Linux without isolation, macOS, Windows**: no helper, and crewmates share the crew user and the **global** token with hostd itself. A process there reads `hostd.token` and can do anything hostd can; binding a pane to a process would be theatre. What holds there: the live-task check, and the documented fact that these servers are a single trust domain. macOS also has no peer pid on a unix socket (`peer_cred` returns `0`), and Windows has neither Yama nor the helper.
- Platform code stays behind `atlas_core::sys`; the helper and its new op are `cfg(unix)` like the rest of `crew/spawn`, the `/proc` reads are `cfg(target_os = "linux")` and every other target answers "not available" (hostd then serves as today).

## Interaction with #968 (network namespace for crewmates)

[#968](https://github.com/codeatlasdev/atlas/issues/968): the egress chain drops loopback after the hook port, so a crewmate's own servers cannot be reached; options named there are a port range per crewmate or a network namespace per crewmate. This note does not depend on its outcome and does not constrain it:

- **Port range**: nothing changes here. The accepted connection is still loopback to the hook port.
- **Network namespace**: a crewmate can no longer reach `127.0.0.1:47631` of the host. Whatever carries the hook (a veth address, or a unix socket bind-mounted into the namespace) the lookup is by connection or pid, not by the host's loopback. The helper op already reads the table of a live session's namespace, and `PeerTask` takes the peer pid (`SO_PEERCRED`) as an alternative key when the transport is a unix socket. In both cases the session table and the `bind` rule above stay the same. The one thing to avoid in #968's design is a transport that NATs many tasks onto one source address with no way back to a socket (a user-space proxy in hostd's namespace would hide the peer; keep the connection end-to-end or hand over a pid).
- The hook port stays allowed by the egress chain exactly as it is; this note adds no port, no nft rule and no provisioning step.

## Dependencies

- R16 and #200 (helper, user per crewmate): the binding only exists there.
- #693 (helper version check) reports a helper that does not know `PeerTask`; no new install step beyond re-running `atlas crew install`, which restarts the helper.
- #947: the worst-of rule in `delegate` stays as a second line, no change.
- #968 and R13 (#710): see Q56 and Q57. Neither is a prerequisite.
- Clients (desktop, mobile, `atlas` CLI, engines' hook files): none. No wire change on the public protocol; the helper's protocol gains an optional field and one op.

## Alternatives

See the options table. The two that came closest: the per-task cgroup as the identity (kernel-attested, survives `setsid`, ties to R13; deferred because it rewrites the memory-cap tree and needs cgroup v2 where this design only needs `/proc`), and the unix socket per task (rejected on the client migration and the mount namespace).

## Risks

- **Planted code and same-user `ptrace`.** A sibling that writes a file the victim's task runs (see the honest limit) is served as the victim; fixed by #1004, not here. With `ptrace_scope = 0` a task can inject code into a sibling's process and be it. The binding is then as strong as the sibling's process is, not stronger. Mitigations: Yama (default on Ubuntu 24.04), report it in `atlas crew status`; the real fix is a user per task (rejected) or a PID namespace per task (not available to a non-root helper's children without `CAP_SYS_ADMIN`).
- **Engines that put their hook or MCP child in a session of their own** (checked on claude, opencode and omp 19.4.9 on macOS with the real binaries, and the claimed behaviour of codex): claude runs each hook command in its own session and its MCP server in the agent's; opencode starts its MCP server in a new session; omp hosts MCP servers in a per-user daemon (`mcp.shared`, default true) that is a child of nothing of the task. A parent chain survives the first two; for omp the task's run sets `PI_CONFIG_FILES` to an overlay with `mcp.shared: false` (`crew-runtime/omp-overlay.yml`), after which its MCP server is a child of that omp (probed: same session as the omp, parent chain through it). codex could not be probed (the account's usage limit), but its hooks and MCP servers are children of the agent by the Rust code (`utils/pty` process groups, no daemon). The real-binary run on VM 110 is part of the end-to-end acceptance.
- **Cost and floods (M1, F3 of the reviews).** Each lookup reads the TCP table of the namespace row by row, stops at the match, at 100 000 rows or at its 250 ms deadline (started before the read) and is then refused; the process scan has its own descriptor cap and the same deadline; the helper runs at most 8 lookups at once (a call over it gets a typed `Busy` and hostd asks again a few times); hostd runs at most 2 per crewmate and lets 16 calls wait up to 2 s. What remains: the TCP table is shared by every crewmate of a namespace, so one that fills it makes the lookups of crewmates beside it refused until it stops (availability, never a bypass), and a task can do the same to its siblings with descriptors or places. The exact `sock_diag` lookup that removes the table read is [#1043](https://github.com/codeatlasdev/atlas/issues/1043); a per-task sandbox or cgroup ([#1004](https://github.com/codeatlasdev/atlas/issues/1004)) closes the sibling case. A short cache is not allowed: the connection is the only thing that names a caller. A call is two lookups per tool call (pre and post) plus a decision.
- **A helper restart** during a task. Covered by the session file; without it the in-flight task's hooks are refused until its turn ends (fail closed, loudly).
- **fd sharing.** A process that sends its connected socket to a process of another task is ambiguous, and `bind` refuses a socket held by two tasks. It cannot make a task into another.
- **hostd-run git** (`Request::Git`) never calls a hook route; the end-to-end run checks that no `git_credential` call comes from a session without a task.

## Acceptance

Unit, `agents/hook_auth.rs`: every row of the `bind` table, including a user that is not the crewmate's, ambiguous holders, and a route with no pane.

Helper, `crew/spawn/server.rs` tests with real processes (the existing test setup runs as the current user and uses a loopback listener):

1. **Sibling impersonation refused.** Two sessions of one user labelled `t1` and `t2`; a process of `t2` connects to a listener; `PeerTask` names `["t2"]`; through the real hook server, that connection posting `crew:<id>:t1` with the crewmate's token gets `403`, the same process posting `crew:<id>:t2` gets its answer.
2. **Ended-task leftover refused.** A process of `t1` that survives the end of its session (`setsid` and double fork) connects after the task ended: `403` with its own pane key and with a sibling's. A process still in the ended session after its leader exited: refused.
3. **Legit calls unaffected.** `atlas mcp`, the omp extension and `atlas hook` of a running task, in the pty and the headless modes, a resumed task, two concurrent tasks of one crewmate at once, a child process of the agent: all served. The routes a crewmate token calls with no pane still work for a live task.
4. **Upgrade path.** A `SpawnReq` JSON without `task` deserializes; a helper without `peer_task` in its `caps` makes hostd serve as before and audit once (any other failure of `PeerTask` is a refusal, never "serve as before"); a helper restart with a task in flight keeps its binding (session file); `ATLAS_HOOK_*`, the token file and the endpoint file are byte-identical to what a previous version wrote (existing tests untouched).
5. **Other callers.** A crewmate that is not isolated, the global token, a webhook, the GitHub webhook: unchanged.
6. **Cost.** `PeerTask` with 200 processes of one user stays under the budget fixed in Q58.

End to end on a real crew server (VM 110, agree the run with `CrewE1` first): two concurrent tasks of one crewmate; from task 2 read the token out of task 1's `/proc/<pid>/environ` and forge task 1's pane on `dev`, `capture`, `ask`, `git_credential`, `/hook/omp/decision`: all `403`; a job left by task 1 posts after it ended: `403`; both tasks' real tools keep working; `sysctl kernel.yama.ptrace_scope` read and reported.

## What changes in the repository when this is built

`crew/spawn/protocol.rs` (`SpawnReq.task`, `Request::PeerTask`, `Response::PeerTask`), `validate.rs` (task label), `server.rs` and a new `peer_task.rs` (the lookup, Linux), `client.rs` (`peer_task`), `engine/launch.rs` and `pty/spawn.rs` (fill `task`), `agents/hook_server.rs` (keep the peer, call the helper, `task_of_pane` live check), `agents/hook_auth.rs` (`bind`), `atlas crew status` (binding on/off, Yama), `docs/crew.md` (hook endpoint paragraph, Not covered: the shared-uid sibling and the hook-port lines), CHANGELOG.
