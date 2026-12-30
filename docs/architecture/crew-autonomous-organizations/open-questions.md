# Open questions

Decisions this baseline cannot take from the code. Each has the recommendation this study would follow if nobody decides, and the work item that waits on it. Questions marked **blocks .29** must be answered before the named item is merged.

## Product and scope

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q1 | Who is Crew for next: one developer, a small team, or people who do not code? (also asked in PR #669) | One developer running crews on their own repositories. Every item in .29 serves that; teams come with R1. | Roadmap order |
| Q2 | Is one crew server one organization, or can an organization span several servers (the desktop's `crew-servers.json`)? | **Decided 2026-11-30 (#804, [crew-groups.md](crew-groups.md)).** A crew server hosts several groups; a group lives on one server; a crewmate is in one group, or in the implicit default group. Teams and charters (R1, #698) are built inside a group later. A group never spans servers: hostd cannot talk to another hostd, and the desktop and the phone list the groups of every server side by side. | R1, #801 |
| Q3 | Should "quiet" runs show anywhere (a counter on the crewmate), or vanish? | Count them on the crewmate and in the audit; never notify. | W1, N1 |

## Authority

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q4 | **blocks .29** May a crewmate delegate to another without the owner approving each delegation? | Default `hold` (a card per delegation); the owner adds `allow` rules for pairs they trust, such as builder to reviewer. | W2 |
| Q5 | **blocks .29** Which database does a zelvo crewmate use: a Neon branch per crewmate, or a local Postgres like CI's? | Local Postgres 18 in the crewmate's compose, seeded with `db:seed:qa`; never the shared Neon dev database. | W4, E1 |
| Q6 | **blocks .29** May a crewmate start `atlas dev` services for ac? ac's `AGENTS.md` says agents never start the stack. | No, until ac's maintainers change that rule. The ac profile lists no services. | A2, E1 |
| Q7 | Should the destructive defaults (`hold` on `rm -r`, force push, `DROP`) also apply to tasks the owner started in `bypass`? | Only to automatic, delegated and stranger origins. An owner who chose `bypass` for their own task keeps today's behaviour. | A1 |
| Q8 | Do codex and opencode crewmates keep running unattended on schedules, with an explicit opt-in, or are automatic tasks refused for them until a wrapper exists (R16)? | **Decided with R16 ([engine-wrapper.md](engine-wrapper.md)).** Until the wrapper, refused unless the crew policy opts in (A3). With it, a headless codex or opencode crewmate runs automatic work with no opt-in, because its calls reach `classify`; the opt-in stays only for an engine whose calls do not (a terminal codex or opencode agent). | A3, R16 |
| Q9 | Should approvals become durable interrupts (end the run, resume the engine session after the answer) instead of a live 30-minute hold? | **Yes, as R15 ([durable-approvals.md](durable-approvals.md), #712):** the live hold stays for the first two minutes, then the run ends and the engine session resumes after the answer, even days later. The live hold in .29 stands until R15 lands; the details R15 needs decided are Q30 to Q34. | R15 |
| Q10 | Is SSH denied by default for crewmates with automatic triggers (git over HTTPS through the GitHub App helper)? | Yes. | A4 |
| Q11 | Is per-crewmate secret delivery by environment variable acceptable for autonomous mode, given egress allows any public host on 443? | Acceptable for .29 with A4 host rules and O1 audit; the broker (R8, [secrets-broker.md](secrets-broker.md), Q40 to Q44) replaces it for every secret set after R8. | R8 |
| Q35 | May a phone grant a tool or an external server, or only revoke? ([capabilities.md](capabilities.md), #704) | **Decided 2026-12-09.** Revoke and grant at one crewmate's scope on the phone (`act`, behind the app's Face ID gate); never a server definition (a command that runs as a crewmate with the owner's secrets) and never a grant at crew, project or team scope. Those are the owner's, on the computer. | R7 |
| Q36 | Do codex and opencode crewmates get external MCP servers before R16, with the A3 opt-in, or only after their calls reach `decide`? | **Decided 2026-12-09.** After R16. Until then they render only `atlas`: `codex exec` approves every tool of a server and opencode runs `--auto`, so a third server's call would run with no rail, rule or audit line. The Tools screen says why. | R7, R16 |
| Q37 | Is a crew group a fifth grant scope (crew, group, project, team, crewmate)? | **Decided 2026-12-09.** No. A group bounds repositories, slots and secrets, and its projects are already a grant scope; "give the ac group Linear" is a grant at each project or, when R1 lands, a team. Revisit if owners ask for it. | R7 |
| Q38 | Which MCP transport ships first: `stdio` (code that runs as the crewmate) or `http` (remote servers, a token in a header, nothing to run)? | **Decided 2026-12-09.** `stdio`: it can be tested offline against the real engines and covers the tools an owner self-hosts for a repository. `http` is a reserved variant of the same file version; a hostd that does not know it fails closed on that one server. | R7 |
| Q39 | Until R8, may a server that needs a secret run? | **Decided 2026-12-09: no.** R8 (#705) makes `exec` the default delivery, so a server with secrets is rendered wrapped by `atlas crew secret exec --name X -- <server cmd>` and the value is only in the server process's environment, never in the agent's or any config. Servers without secrets ship first; the secret path lands after #705 merges. **Landed ([#991](https://github.com/codeatlasdev/atlas/issues/991)):** `secrets: [names]` on the definition (additive, version stays 1: an older hostd fails closed on that file), rendered `secret exec --env N=N -- <atlas> crew mcp-exec --keep N -- <cmd>`, a missing or revoked secret is `mcp_server_unavailable {code: secret}`. | R7, R8 |

## Durable execution

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q12 | Which actions count as external and non-idempotent for a software crew? | `git push`, `gh pr create`, `gh pr merge`, `gh pr comment`, `gh issue comment`, `gh api` with a non-GET method, `curl` or `wget` with a body or a non-GET method, plus anything a profile labels `deploy` or `external`. The list lives in hostd defaults plus profiles. | D2 |
| Q13 | Should a paused crew keep held approvals open, or cancel them as today? | Cancel, as today (pause means stop). | A6 |
| Q14 | Default missed-run behaviour for schedules after downtime: fire once (today) or skip? | Keep fire once as the default; offer `skip` per trigger. | W1 |

## Budgets and reporting

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q15 | Budgets in USD, tokens or wall time? | All three as optional limits; the UI states which engines report USD. | W3 |
| Q16 | Should crew show dollar estimates computed from token counts and model prices? | No. Only what the engine reports. | W3 |
| Q17 | Should failures and parked cards push to the phone? | Yes for both, with the existing privacy invariant. | N1 |
| Q18 | When does the push relay go live? Until then attention rests on the apps and Telegram. | Not a .29 dependency. | Outside |

## Interop and experience

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q19 | Who would consume an AG-UI stream of crew runs: dashboards in ac, zelvo or wi, CopilotKit embeds, Slack or Teams? | Answered (the maintainer's go on #987): build R10 now. The consumer is any AG-UI 1.0 client, proven by the pinned conformance corpus and the real `@ag-ui/client` 1.0.5 (watch, attach, reconnect with `Last-Event-ID`). [agui.md](agui.md). | R9, R10 |
| Q20 | Should a crewmate thread accept client-sent history (AG-UI's model), or only the newest message? | Only the newest message; hostd owns the session. **Taken as the default by [agui.md](agui.md)** (Decision 11): client history, `state`, `tools` and `context` are ignored and counted. | R10 |
| Q21 | Should the desktop crew tests keep reading `apps/mobile/test/fixtures`, or should fixtures move to a shared `testdata/` folder? | **Decided 2026-12-09 (#679).** Move to `testdata/crew/`: the Rust tests write every crew contract fixture there and the desktop (bun) and phone (Flutter) tests read it from the same path; a fixture only one client reads may stay in that client's tree, and no file exists in two places. Tests read fixtures, never Rust sources. | B6 |
| Q85 | May an `agui` crewmate run automatic, delegated or stranger-origin tasks without the A3 opt-in? Its tools that hostd executes are decided; the agent's own backend tools are not seen before they run (AG-UI has no mid-run channel). | No: the engine is "cannot decide unattended" like codex before R16. `allow_unattended_engines` opts in, a stranger's text is refused. Revisit if shell and file tools are ever offered as frontend tools (agui.md, Alternatives). | R9 |
| Q86 | What does hostd send to a remote AG-UI agent, and how much of the thread does it keep? | History retained up to 256 KiB (whole oldest turns dropped), `state` round-tripped up to 64 KiB, `context` only the crewmate's name, role and project name; never memory, secrets, environment or other crewmates. | R9 |
| Q87 | Which clients get the outbound stream, and with which scopes? | Only a named consumer (Q19). Tokens are `read` (watch) or `act` (start a run, answer `choose` and `input` cards), minted on the desktop, untrusted (`no_auto`) until the owner marks them `trusted`, never `approve`: approvals reach AG-UI only as `{state}` until R15 makes them cards. | R10 |
| Q88 | Where does the outbound endpoint listen? | A listener of its own, off by default (`agui/listener.json`, `crew_agui_set`), `127.0.0.1` unless the owner says otherwise, the port configurable (default 4780) and never the hook server's; reached through the operator's HTTPS like `/github/webhook`; never the hook token. (Changed on the maintainer's go: the first draft shared the hook server's port.) | R10 |
| Q89 | Is a task that parks on a card and is answered one AG-UI run or two? | Two: `RUN_FINISHED{interrupt}` closes the run and the answer starts `<task>.<n>` on the same thread, as the spec requires of an interrupt; the native `crewmate_task` stays one task. | R9, R10 |

## Secrets

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q40 | Secrets that exist when R8 lands (all delivered as environment today): move them to leases on upgrade, or leave them as `env` until the owner moves them? | **Decided 2026-12-09 (#705).** Leave them. A secret an engine reads at start (its provider key) breaks if moved without the owner knowing. A banner lists them and one action (`atlas crew secrets <target> mode --all lease`, a button on the desktop) moves them. Only secrets set after R8 default to `lease` ("by default" in #705's acceptance reads that way). | R8 |
| Q41 | Which task origins may lease a secret with no rule written? | **Decided 2026-12-09 (#705).** Everyone but `stranger`, by one shipped rule (`default.secret-stranger`); a tainted task (one that read untrusted content) waits for the owner per secret unless a rule allows it. Not `hold` for automatic and delegated tasks: an unattended schedule that needs `NPM_TOKEN` would stop at a card nobody sees. An owner who wants a card writes a `hold` rule on `secret.read`. | R8, R7 |
| Q42 | GitHub App tokens: keep one shared token per repository (up to an hour) with audit and scrub added, or mint one per task and revoke it at the task's end (`DELETE /installation/token`)? | **Decided 2026-12-09 (#705).** Shared, as today, every helper request audited with the task. Per-task tokens cost a mint per task and a revoke that would break a concurrent task of the same repository; choose them only if a leaked token's hour matters more than that. | R8 |
| Q43 | Storage at rest: a file at 0600 in a 0700 directory (as today), `systemd-creds` for a data key outside the crew home (systemd 250, optional), or an OS keychain? | **Decided 2026-12-09 (#705).** File at 0600 in v1. `systemd-creds` as a later option on servers that have it (it protects a disk image or a backup, not a running host). No keychain: crew servers are Linux and hostd is headless. | R8 |
| Q44 | May an agent print a leased value (`atlas crew secret get`), or only hand it to a process (`exec`)? | **Decided 2026-12-09 (#705), changed from the first recommendation.** `exec` only by default: a printed value is in the agent's transcript and so in its model provider's logs. `get` is an owner opt-in per secret (`allow_print`), audited with `via: get`. | R8 |
## Network and containers

Design: [crew-network-and-containers.md](crew-network-and-containers.md) (#968, #969).

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q50 | Which container runtime for an isolated crewmate: rootless Docker or rootless Podman? | Rootless Docker, opt-in and started on demand: it ran a compose file with `healthcheck` + `service_healthy` unchanged; Podman's compose path hung on it in the same setup (cause unproven). Podman is cheaper idle (~50 MB while serving vs ~160 MB PSS). | #969 |
| Q51 | May the spawn helper and the provisioning service gain `CAP_SYS_ADMIN` (to create and `setns` into a network namespace per crewmate)? | Yes: used in one `pre_exec` step before `setuid`; both are already root-equivalent for files. The alternative is the shared-loopback port range, which does not fix hardcoded ports or docker. | #968 |
| Q52 | Which address range for the crewmates' veths? | `198.18.0.0/15` (RFC 2544), a `/30` each, `--net-prefix` to move it. | #968 |
| Q53 | Are containers on for every crewmate or opt-in per crewmate/group? | Opt-in (`containers: true`), lazy start, stop after 10 idle minutes, at most 2 daemons at once. | #969 |
| Q54 | Do IPv6-only crew servers get the namespace mode? | No: the install self-test keeps them on the current mode (a v6 namespace with ULA + NAT66 is a later change). | #968 |
## Hook task binding (#951)

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q55 | When a server's helper is older than hostd and does not know `PeerTask`, should hostd serve hook calls as today (and audit once) or refuse them? | Serve as today, audit `crew.hook_binding_off` once per run and show it in `atlas crew status`: a refused approval breaks every task until the operator re-runs the install. | #951 |
| Q56 | Identify the calling task by its session or by a per-task cgroup? | Session now (needs only `/proc`, no cgroup v2, no change to the memory-cap tree); a leaf per task when R13 (#710) rewrites the cgroup tree, since a cgroup survives `setsid` and a session does not. | #951, R13 |
| Q57 | Should the operator be able to require `kernel.yama.ptrace_scope >= 1` for isolation to start? | Report it in `atlas crew status` and the audit, never block: Ubuntu 24.04 has it on, and a server that has it off still gets every other protection. | #951 |
| Q58 | The time budget of one `PeerTask` lookup on a busy hook path. | 20 ms with 200 processes of the crewmate's user; measured in the helper test, and a larger result is a reason to add a per-user index, not a cache. | #951 |

## Dry runs and evals

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q60 | Where does a dry run execute: in a scratch hostd built on a read-only snapshot of the live configuration, or in the live hostd with a "do not touch" flag on the task? | Scratch. The live hostd's runner has a dozen side effects (checkout, GitHub reporter, notification, gate, summariser) that a flag would have to guard one by one; a scratch hub has none of them to guard, and a test proves the live directory, `PATH` and the network are untouched ([dry-run-evals.md](dry-run-evals.md)). | R11 (decided 2026-12-09, see [dry-run-evals.md](dry-run-evals.md) "As built") |
| Q61 | When a replayed call is `hold` or `deny` under the policy being tried, does the replay stop there, or continue? | Continue, and mark every later step `after_stop` and count it apart: a recorded transcript cannot branch, and the later steps still show which calls the rules would have caught. The report says "decisions, not outcomes". | R11 (decided 2026-12-09, see [dry-run-evals.md](dry-run-evals.md) "As built") |
| Q62 | Who records transcripts, and may they be committed? | Opt-in per crewmate (`recording.json`, off by default), scrubbed of secret values, 0600 in the crewmate directory, capped and never uploaded. Only a maintainer's own task on a public repository may be committed as a fixture, reviewed like code. A real codex recording (#946) is the first. | R11 (decided 2026-12-09, see [dry-run-evals.md](dry-run-evals.md) "As built") |
| Q63 | How are scenarios scored, and what does the scheduled run do on a failure? | Per RFC bullet: `pass`, `fail`, or `pending(R<n>)`, with a committed baseline as a ratchet (a regression fails; an improvement asks for the baseline to be updated). The scheduled run keeps one labelled issue, edited in place and closed when green. A live eval with a real engine and an API key is a separate, later item and never in the schedule: this one costs nothing. | R11 (decided 2026-12-09, see [dry-run-evals.md](dry-run-evals.md) "As built") |
| Q64 | May a crewmate on a live server be saved with a dry-run engine (a demo or onboarding mode, "try Crew without a key")? | No in v1: it would run under the unattended rules (`engine::can_ask` is false for it) and show nothing of a claude or omp crewmate's decisions, and a rolled-back hostd would fail it on an unknown engine kind. The dry-run engine belongs to the scratch hub. Revisit when onboarding asks for a demo. | R11 (decided 2026-12-09, see [dry-run-evals.md](dry-run-evals.md) "As built") |

## Organization memory (R3)

Decided in [organization-memory.md](organization-memory.md) (2026-12-09); listed so a maintainer can overturn them.

| # | Question | Decision | Waits |
|---|---|---|---|
| Q22 | May a crewmate write to a scope shared with others (`crew`, `team`, `project`) without the owner approving each record? | **Decided.** The default is `review` for every shared scope (the record is `pending`, never injected), `allow` only for the crewmate's own scope. The owner loosens per scope in `knowledge/policy.json`. | R3 |
| Q23 | What may a task that descends from a stranger's text (taint) write and read in organization memory? | **Decided.** It may write to its scopes, but the record is always `pending`, carries the taint and, once approved, reaches a prompt only inside the `UNTRUSTED CONTENT` quote. It reads its own crewmate scope only. | R3 |
| Q24 | Does a crewmate's knowledge move with it when it is exported to another server? | **Decided.** No. Records belong to the organization (the server), not to the crewmate; `store::archive` exports memory only. | R3 |
| Q25 | Is the `team` scope a group or R1's team? | **Decided.** A group until R1 lands (G1, [crew-groups.md](crew-groups.md)); one function resolves it, so R1 changes one place and no stored record. | R1 |

## Organization

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q26 | Does `reports_to` imply a delegation allow rule? | **Decided 2026-12-09 ([organization.md](organization.md), #698).** No. Structure is not authority: delegation stays the owner's `delegation` section of the crew file (default hold, Q4). The editor offers one explicit button that writes the pair. | R1, R5, R6 |
| Q27 | Teams: one per crewmate or several; do they exist in the default group? | **Decided 2026-12-09 ([organization.md](organization.md), #698).** At most one team per crewmate, one level (no team inside a team), and only inside a real group: the default group has no home for a team file. Charters and `reports_to` work there too. | R1, R3, R5 |

## Audit

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q70 | Who is the trust root of an export: the server's own key (trust on first use, a pin on the owner's machine), or the owner's key only (the server signs nothing)? | Both, in layers: the server key signs every export and head (namespace `atlas-audit`), the owner may countersign with their own key (`--countersign`), and a reviewer who needs more than the server's word asks for the countersigned file. An export is useful with no owner key set up, and a rewrite by someone holding the crew user stays visible against the owner's pin. | R14 |
| Q71 | Does an export carry the content of the lines, or only an envelope? | Envelope by default (an allowlist of fields: who, what kind, which task and rule, when, hashes), the content with `--with-content`, and a line that matches a secret as it is now is elided in either mode. A leaked secret that was never a known secret is not found by any redaction; the header says `redaction: "exact-values"`. | R14 |
| Q72 | Is the chain a switch or always on? Does verification fail the server when it breaks? | Always on, no switch (a silent off would be one more way to hide an edit). A broken chain is a report and an exit code, a chip on the desktop and phone, and one durable crew-wide line; it never stops a crewmate or refuses a task. | R14 |
| Q73 | Does the phone's `mobile/audit.log` (what a paired phone commanded; unbounded, no lock, no `seq`) join the chain? | Yes, in the same PR: it goes through the same writer (one `write` per line under a lock, a `seq`, the same bounds as the crew logs), because "who did what from a phone" is evidence too. Its existing lines are sealed by `audit_chain_started`. If the maintainer prefers a smaller R14, it stays out and the note says so. | R14 |
| Q74 | Anchor heads outside the machine (a timestamp authority, a public ledger, git notes) so a rewrite by the crew user is detectable without the owner's pin? | No for v1 (a network service and a trust root this baseline avoids). The pin on the owner's machine and the owner countersignature cover it; an anchor is a later option for customers that need to prove a time to a third party. | R14 |

## Digests and value reports (R4)

Raised by [digests.md](digests.md) (#701, 2026-12-09). Each row says what the note builds if nobody decides.

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q75 | Is a digest on by default, and is a window with nothing in it sent? | **Decided 2026-12-09 (maintainer, as written).** Off until the owner enables one (a preset in Settings: daily 08:00 or weekly Monday 08:00), so a server that never does keeps today's messages. A window with no finished task and nothing needing a person is not sent; the history records `sent: false`. A scheme that opens a task in the app from a digest is a later addition: today links are pull request and issue URLs only. | R4 |
| Q76 | Which channels does a digest use, and does it reach the desktop? | **Decided 2026-12-09 (maintainer, as written).** The notification policy's `digest` channels, default Telegram only and held by quiet hours (N1). Push (`{kind: "digest"}`, no count or name) is opt-in through `channels.digest`. Desktop and phone have no push of their own for it (no `crew_digest` event): they list the digests when their screen opens. | R4 |
| Q77 | May a digest say a pull request was merged, given hostd does not record it? | **Decided 2026-12-09 (maintainer, with one change).** Only from a lookup at build time (`pulls/<n>` through the crew's GitHub App installation token, never a `gh` login, at most 25 per report, 5 s each, stamped `checked_at`, `unknown` on any failure, `lookup: false` turns it off). No webhook store in R4; recording `pull_request` events is a later item if owners want merge counts for installs without a lookup. | R4 |
| Q78 | May an owner enter a baseline ("this routine takes me 20 minutes") so a report can show time saved? | **Decided 2026-12-09 (maintainer, as written).** No. R4 reports elapsed time and counts of tasks and never multiplies one by an estimate. If it is ever added it is a separate section labelled "your estimate", never mixed into a measured total, and R2's goals are the place where an owner states what a metric means. | R2 |
| Q79 | Who may read or change digests, and do agents ever see them? | **Decided 2026-12-09 (maintainer, as written).** Owner clients read and change them; a phone reads (`read` scope) and changes nothing, like the policy; a `crewmate:<id>` connection is refused both. A digest is never put in a prompt, an agent route or R3's organization memory: text about other crewmates' work is text an agent would trust. Scopes are crew, group and crewmate; the team scope switches on with R1's `team_members` and is refused before. | R4, R1 |

## Resource limits (#710)

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q65 | Does R13 give each task its own cgroup leaf under `cm-<slug>` (the identity #951 and Q56 want), or keep the flat leaf? | Keep the flat leaf. Nothing R13 promises needs a leaf per task, it cannot be switched on in place while a leaf has processes, and a rollback to a flat helper would fail every spawn. The note specifies the later step (memory cap and `memory.oom.group` on the inner node, attribution by each task leaf's own `oom_kill`, `cgroup.kill` at task end) and splits `Leaf` into node and join target now so the step is small. | R13, #951 |
| Q66 | Should a CPU cap exist by default, or only fair weights? | Weights only by default (every leaf at the kernel's `cpu.weight` 100, no configuration): fair under contention, nothing wasted when idle. `cpu_max_pct` is opt-in, per crewmate, group or server, not multiplied by `concurrency`. | R13 |
| Q67 | How long may one crewmate's heavy job hold a slot of the machine-wide queue, and who enforces it? | The earlier of the task's remaining `wall_minutes_per_task` and `heavy_hold_minutes` (default 60, `0` takes it off; 60 is three times the longest of 870 recorded runs), counted from the moment it holds the slot. Two layers: `atlas work run --heavy` stops its child from two environment variables hostd sets for crewmate agents (graceful, exit 124, a sentence), and hostd ends any crewmate's holder past the limit through a new helper request that checks the pid, the owner and the flock itself, audited as `heavy_stopped`. A person's or an admin's own runs are never limited. | R13, #970 |
| Q68 | Disk limits: weights, caps, or both, and on which device? | Caps only (`io.max` bytes per second), off by default; weights do nothing without BFQ or `io.cost` and VM 110's disk reports scheduler `none`. One device: the whole disk under `/var/lib/atlas-cm`, reduced from a partition to its disk, a dm or md device as it is, and "not available" with the reason for anything that is not exactly one block device. | R13 |
| Q69 | Replace the `1777` sticky queue directory of #976 with a dedicated `atlas-heavy` group, given by the spawn helper as the one supplementary group of every crewmate? | No: keep `1777`. A group decides who may enter the queue, not how long a member holds a slot, which is what hostd's enforcement (Q67) does. It costs a provisioned group, a change to the helper's deliberate `setgroups(0)`, the group on every crewmate process and a rollback that locks crewmates out of the queue. Revisit when a server has accounts that are not crewmates and must be kept out. Independent of the group: hostd creates `slot-<i>.lock` itself so a crewmate cannot own or remove it. | R13, #970 |

## Organization architect

Proposed in [architect.md](architect.md) (#703). Unanswered: each row has the default the note recommends, and none is a maintainer decision yet.

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q137 | Who runs the draft turn on a server with no crewmate yet, the common first-day case? | The owner names a drafter crewmate; with none, the baseline (no model) and `blueprint_submit` from the owner's own coding agent through the CLI or MCP. No dedicated architect Linux user in v1 (it would be one more account with engine credentials). | implementation |
| Q138 | May a proposal carry capability grants for already-registered servers? | Yes, as an explicit `grants` operation, ticked per operation, applicable only from the computer. Without it a registered server needs a second round by hand. | R7 |
| Q139 | Are proposed triggers created disabled? | Yes; each has an `enable` tick on the card. | W1 |
| Q140 | May the phone apply a plan that carries no policy or grant operations (crewmates, teams, triggers only: what `act` already allows)? | No in v1: one rule, "applying is on the computer", is easier to state and audit. Revisit with phone usage. | implementation |
| Q141 | May a proposal name `mode: bypass`? | No; the owner flips it afterwards with the command they already have. | A1, Q7 |
| Q142 | Should delegation pairs (builder to reviewer) be proposable? | No: they stay "Suggestions that need your own click", consistent with Q4 and Q26 (structure and proposals are not authority). | W2, R1 |
| Q143 | Retention: how long are declined and applied blueprints and their `raw.txt` kept? | 20 blueprints, declined ones 30 days, `raw.txt` deleted with its blueprint. | implementation |
| Q144 | May a repository URL be scanned on a crew server, or only a local path? | Both: a URL through the mirror a task already uses, as the drafter's user. A server with no network access for the drafter gets `crew.blueprint.scan_unreachable` and can still draft from a description. | A4 |
| Q145 | Is one blueprint one group, or can it span several? | One group (R1 decision 1; Q2): a plan that creates two groups is two blueprints. | R1 |
| Q146 | Do the goals section (R2) and a role-labels section (R5) wait for their items in the format, or ship as empty reserved sections? | Wait: a section is added by the release that writes it, as a later format version; an older validator refuses an unknown key, which is the closed-format rule. | R2, R5 |

## Goals (R2)

Proposed in [goals.md](goals.md) (#700). Unanswered: each row has the default the note recommends, and none is a maintainer decision yet.

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q129 | May an agent's reported number count as a goal's current value, or only a number the owner or hostd entered? | Counted when the task is untrusted-free, always labelled "reported by", never for `owner` and `hostd` metrics; tainted values shown, not counted. | R2 |
| Q130 | Where do goals live: a server-level `goals/` (this note) or inside the group's directory like R1's teams? | Server-level, so the default group, server-wide goals and a deleted group's history all work; `scope` says what a goal is about. | R2 |
| Q131 | Should a goal review be a schedule trigger on the owner, as #700 and `digests.md:166` word it, or run by the goal ticker through `gate_goal`? | The goal ticker: a trigger lives in `crewmate.json`, which a rolled-back hostd rewrites and then runs as a plain schedule with no goal, budget or evidence (Alternatives). The review still passes through the one gate and the one ticker. | R2 |
| Q132 | Should R2 write a hostd `system` knowledge record per review (R3 reserves that source kind for hostd-written records and names R2's evidence)? | No: reviews call `knowledge_add` as any agent (provenance, policy and owner review of R3); evidence references records by id. | R2, R3 |
| Q133 | Default budget for a goal with none set: none (bounded by cadence, `wall_minutes_per_review` 30, the crewmate's budget and the queue cap), or a default of one review per period? | None, with the create reply saying "no budget set" and `wall_minutes_per_review` always on. | R2 |
| Q134 | Does a review skipped because its owner was over the crewmate's daily budget run later in the day, or is the occurrence lost? | Lost and recorded (`review_skipped {budget}`), like W1's skipped schedule; `goal_review_now` is the manual make-up. | R2 |
| Q135 | May the phone delete a goal or loosen a goal's budget? | No to both: delete is desktop and CLI only; from a phone `goal_set` may only tighten a budget (matching `mobile/mod.rs:612-613`, where limits are the owner's on the computer and only the card's raise is on the phone). | R2 |
| Q136 | Notify the owner when a target is reached, or only mark it in the view? | One message per goal (category `done`, key per goal), through N1, so quiet hours hold it. | R2, N1 |

## Routing (R5)

From [routing.md](routing.md) (#702). These are open: the note builds on the recommendation of each until the maintainer answers.

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q120 | Should a candidate whose pair is `allow` outrank one whose pair is `hold`? | No. Rank by load only; the owner who wants a card-free path writes an allow rule for the role. | R5 |
| Q121 | May the phone edit role labels, given that adding one an `allow` routing rule names switches the rule on and skips the owner's card? | Removing a label, and adding one no allow rule names, are `act`; adding one an allow rule names (or a team such a rule names) is desktop-only, enforced by hostd. | R5 |
| Q122 | Should the charter's `owns` globs join the ranking or the eligibility? | Not in R5; add after R4's digests show misroutes. | R5, R4 |
| Q123 | When nobody has the role, fall back to the caller's manager? | No. Refuse with `no_candidate` naming the manager; the agent chooses. | R5 |
| Q124 | Defaults of `max_fanout` (5) and `max_tree` (12); does `max_tree` bound explicit `to` delegations too? | 5 and 12, routed calls only; `max_fanout` counts every outstanding routed child, waited or not. | R5 |
| Q125 | Does a routing rule also decide an explicit `to`? | Yes: one question, one answer, whichever road the agent took. | R5 |
| Q126 | Pull routing (a role queue members claim from) instead of push at send time? | Not now; measure imbalance from R4's digests first. | R4, later |
| Q127 | Should "Allow and remember" on a routed card exist? | Yes, desktop only, audited. | R5 |
| Q128 | Should `roster` show names and load to every agent of the group? | Yes, bounded to the group, names quoted, counts and state words only. | R5 |
| Q147 | Should role labels travel with an export and import (R1's `from_archive` clears them today)? | No in R5: an archive must not be able to switch on an allow rule; the import report names the crewmates that had labels. | R5, R1 |

## Questions the audits could not answer from code

These need a run on a real crew server and are part of E1's checklist:

- Do headless-engine crewmates in production have hooks that report tool calls? Code says it depends on each engine's config; nothing in `atlas crew install` sets it ([research/audit-surfaces-ax.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/audit-surfaces-ax.md) §7).
- Does a terminal claude crewmate stay in its own ask mode when hostd is unreachable (`atlas hook` never fails, [research/audit-runtime-authority.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/audit-runtime-authority.md) §7)?
- Are ports isolated between two worktrees of the same repository on one crew server when `atlas dev` runs for both?

## Durable approvals (R15)

Raised by [durable-approvals.md](durable-approvals.md) (#712, 2026-12-09). Q9 is answered there; these are what that design leaves to the maintainer. Each row says what the note builds if nobody decides.

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q30 | Does a task suspended on an approval keep its crewmate's queue blocked, as every parked card does today? | **Decided 2026-12-09: no.** It holds no run slot; it keeps its own work tree and session pin, the crewmate's other tasks run in work trees of their own, and on the answer it re-enters the queue at the head. A crewmate with no Git project has one tree, so its queue waits (named, visible on the card). | R15 |
| Q31 | How long may an approval wait, and may the owner change it? | **Decided 2026-12-09.** 72 hours by default, `approvals.expires_hours` in the crew policy file from 1 to 336 (14 days, under claude's 30-day transcript retention). | R15 |
| Q32 | Should an approval wait live for a short time before the run ends, or end the run as soon as the call is held? | **Decided 2026-12-09.** Live first: `approvals.suspend_after_s`, default 120, `0` suspends at once, `approvals.hold: "live"` turns durable approvals off. An owner at the desk keeps today's behaviour (no kill, warm prompt cache); only a wait that lasts becomes durable. | R15 |
| Q33 | When nobody can answer right now (no desktop, no phone, no linked Telegram chat), should the call be suspended instead of denied at once? | **Decided 2026-12-09.** Yes, for every origin. A denial lets the agent carry on without the thing it needed; a suspension makes an unattended crew ask in the morning. The owner is told through the notification policy (`needs_you`). | R15 |
| Q34 | When an approval expires, does the task fail (as every unanswered card does) or resume with the call denied? | **Decided 2026-12-09.** Fail with `crew.approval.expired`: a run that resumes days later on a denial spends budget nobody is watching. The engine session stays on disk for a new task. The owner is told on expiry through the same channel and quiet rules as any failed task. | R15 |

## Streaming and revisioned sync (R12)

Raised by [streaming-sync.md](streaming-sync.md) (#709, 2026-12-09). Each row says what the note builds if nobody decides.

| # | Question | Recommendation if undecided | Waits |
|---|---|---|---|
| Q80 | Is the revision log kept on disk, so a phone's cursor survives a restart of hostd? | No. In memory under an epoch: a restart or a cursor older than the 8192-object ring is a snapshot, which is what clients do today. Revisit if `hostd.log` shows restarts more than daily. | R12 |
| Q81 | Does a crewmate's claude turn always ask for partial messages, or only while a client wants the stream? | Always, for every crewmate whose claude has the flag: the cost is the engine's own stdout (about 67 times the reply, dropped line by line as it is read), and hostd cannot know at spawn whether a phone will open the thread an hour later. A crew policy switch can come with a measured cost. | R12 |
| Q82 | May a client that asks for `crew_sync` be pushed a slim `crewmate_task` (id, state, result, error) instead of the whole task? | Yes, opt-in only; everyone else keeps the whole task. It cuts the 50 pushes of a 50-step run from about 175 KiB to 5 KiB per client and ends the refetch they cause. | R12 |
| Q83 | Is streamed text ever stored, so a client that opens the thread after a restart of hostd sees the part already written? | No. Text is a live view of what the task's `reply` becomes; a restart resumes the task as a new turn, and the settled reply is on the task. | R12 |
| Q84 | May a client see a model's thinking or the partial input of a tool call (`thinking_delta`, `input_json_delta`)? | Never. Dropped at the engine's line, before the sink. Revisit only with a named consumer and the `approve` scope. | R12, R10 |
