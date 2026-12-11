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
| Q11 | Is per-crewmate secret delivery by environment variable acceptable for autonomous mode, given egress allows any public host on 443? | Acceptable for .29 with A4 host rules and O1 audit; the broker (R8) replaces it. | R8 |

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
| Q19 | Who would consume an AG-UI stream of crew runs: dashboards in ac, zelvo or wi, CopilotKit embeds, Slack or Teams? | Build the inbound engine (R9) first; the outbound stream (R10) only with a named consumer. | R9, R10 |
| Q20 | Should a crewmate thread accept client-sent history (AG-UI's model), or only the newest message? | Only the newest message; hostd owns the session. | R10 |
| Q21 | Should the desktop crew tests keep reading `apps/mobile/test/fixtures`, or should fixtures move to a shared `testdata/` folder? | **Decided 2026-12-09 (#679).** Move to `testdata/crew/`: the Rust tests write every crew contract fixture there and the desktop (bun) and phone (Flutter) tests read it from the same path; a fixture only one client reads may stay in that client's tree, and no file exists in two places. Tests read fixtures, never Rust sources. | B6 |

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

## Questions the audits could not answer from code

These need a run on a real crew server and are part of E1's checklist:

- Do headless-engine crewmates in production have hooks that report tool calls? Code says it depends on each engine's config; nothing in `atlas crew install` sets it (research/audit-surfaces-ax.md §7).
- Does a terminal claude crewmate stay in its own ask mode when hostd is unreachable (`atlas hook` never fails, research/audit-runtime-authority.md §7)?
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
