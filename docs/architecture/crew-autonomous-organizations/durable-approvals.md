# Durable approvals: a held call ends the run, the engine session resumes after the answer

Design note for [#712](https://github.com/codeatlasdev/atlas/issues/712) (R15, [recommended-architecture.md](recommended-architecture.md) section 4, "Later layers"). It answers open question [Q9](open-questions.md) and takes the alternative that A5 left open: "durable interrupts that end the run and resume the engine session later". Same seven fields as every recommendation in this folder. Grounded in `main` at `7f7fc720` (2026-12-09); `[INFERENCE]` marks what was derived and not observed.

## Decisions

1. **A held call keeps the live wait first, then becomes a suspension.** For the first `suspend_after` seconds (default 120) a held call behaves exactly as today: the engine process waits, an answer from a person at the desk continues the very same turn, nothing is killed and the prompt cache stays warm. After that, or at once when nobody can answer now (Q33), hostd **suspends** the task: it ends the turn, frees the agent slot and the process tree, stores everything needed to continue, and waits with no process at all. The answer, minutes or days later, starts a **new turn on the pinned engine session** (Q32 asks whether the live phase should exist at all).
2. **Suspension is a task state, not a process.** The task is `waiting_action` with a new card kind `approval` (`TaskAction::Approval`), the state every other card already uses. `TaskState` does not change (D1's rule); old clients render an unknown card kind as the neutral "update Atlas" row (F1, `apps/mobile/lib/features/crew/chat/action_card.dart:366`, `apps/desktop/src/lib/crew/chat/TaskActionCard.svelte:164`) and still see the pending approval itself (decision 5).
3. **One record, three places.** The card on the task holds what resuming needs (the call, its classification, the engine session pin, `expires_at`); `approvals.jsonl` (A5) keeps its append-only line per event and gains `suspended` and `resumed`; the audit gains `approval_suspended` and `approval_resumed`. The card is hostd-private like the rest of `tasks.jsonl`.
4. **Every engine that decides calls suspends, by the way it can**, with a kill as the backstop for all of them: claude through the permission tool's own `interrupt`, omp through a block and the RPC `abort`, codex and opencode by ending the turn (hostd's `TurnCancel`). All four resume non-interactively with the flag hostd already passes (measured, table E below). Terminal (PTY) agents, a call too large to store, and an engine with `suspend: false` in `data/agents.json` **keep today's live hold and its 30 minutes** (fallbacks).
5. **The answer path does not change.** `agent_approve {pane, req, allow, scope?, comment?, action_hash?}` answers a suspended approval exactly as a live one: the prompt stays registered in `AgentHub` (and is registered again after a restart) so Desktop, Mobile, Telegram, voice and the relay need no new command and no new reply. `action_hash` binds the answer to the call as in A5.
6. **Resuming is not a restart and not a replay.** The new turn's prompt says what the owner decided and, for an allow, to run exactly that call again; the call then meets `decide` a second time and passes through a **one-shot ticket** bound to `(task, tool, action_hash)`. `restarts` and `resumed` are not touched, so the two-restart cap (`MAX_RESTARTS`, `runner/recover.rs:19`) does not eat approvals.
7. **Policy is read again, never replayed.** A suspended approval is re-classified when the policy, the mode or the task's grants change (it ends by itself, audited with the rule), when the answer arrives, and when the agent makes the call again. A `deny` rule always wins over a day-old allow; a hold rule that was not the one the owner saw asks again.
8. **It expires.** `expires_at` is stored (default 72 hours, `approvals.expires_hours`, 1 to 336) and survives restarts. At expiry the call is denied, the task ends `failed` with `error_code: crew.approval.expired`, as every card that nobody answers ends today and the owner is told through the same channel and quiet rules as any failed task (Q34, decided: fail, not resume with a denial).
9. **While suspended nothing runs and nothing spends.** The agent slot and the memory cap are free; the task's wall clock does not run (the guard lives per turn, `budget/wall.rs`); the daily budget is asked before the resumed turn like any later turn (`runner/budget.rs` `before_turn`).
10. **A suspended task does not hold its crewmate's run slot** (Q30, decided 2026-12-09: the point is that nothing waits, and a crewmate blocked for days on one card is not a crew that works alone). It keeps its own work tree and its own session pin; the crewmate's other queued tasks run, each in a work tree of its own; on the answer the task re-enters the queue at the head. Two things force a handled exception, both named and tested: (a) the crewmate's `session.json` is one file per crewmate, so on suspension it is released (the suspended task resumes from its pin, the next task starts its own session; the last writer wins after the resume, as with `concurrency` above 1 today); (b) a crewmate with **no Git project** has one work tree and a suspended task keeps it, so that crewmate's queue waits (`holds_queue` on the card, visible to clients). A Git crewmate's suspended task keeps the crewmate's main tree, and a task that starts meanwhile gets a worktree of its own (`runner::suspend::tree_taken`), so `concurrency` 1 does not block it.
11. **No new command, no new push event, no `TaskState`, no `PROTO` change.** Additive: the `approval` card kind, `suspended` and `expires_at` on the existing `agent_approval` event and `crew_attention` item, the `approvals` object of the crew policy file, the capability `durable_approvals` in `info.caps`.
12. **`ask_user` stays a live hold in this item.** It is the same class of wait (`agents/hook_server.rs:584-650`, 30 minutes), but its answer is free text that becomes a tool result, not a gate on a call, and #712 asks for approvals. Everything below (the pin, the card, the resume prompt) is generic, so it is one more branch in a follow-up, not a redesign.

## How this was measured

Real engines on this Mac (arm64, 2026-12-09), driven with scripted tool calls so no model chose what to hold: claude 2.1.332 with a stdio MCP permission tool that never answers, codex-cli 0.172.0 against a fake Responses server with a `PreToolUse` hook that sleeps, opencode 2.0.16 against a fake chat-completions server with a plugin whose `execute.before` never returns, omp 19.4.9 in `--mode rpc` with an extension whose `tool_call` handler never returns. Each engine was killed while the call was held, then resumed with the flag hostd uses. The scratch scripts are not in the repository; the experiments become the tests of the implementation (Acceptance, items 11 and 12).

| # | Observed |
|---|---|
| E1 | **claude.** The hold is a live process: the engine plus the `atlas mcp` child, 314 MB resident together in a tiny session (`ps`, one MCP server). The session id is in the first `system/init` event, before any tool runs. Killed while held (SIGKILL), `~/.claude/projects/<cwd>/<id>.jsonl` has the user message and the assistant `tool_use`, no result; closing the MCP pipe first gives a synthetic `tool_result` with `is_error: true` and "Connection closed". `claude -p --resume <id> "<prompt>"` continues the same session (same id back), the model checked the file, saw the call had not run and made it again, with its own permission check. Retention: transcripts are deleted after `cleanupPeriodDays`, **30 by default** (documentation, [settings reference](https://code.claude.com/docs/en/settings-reference); not measured). |
| E2 | **claude, graceful.** The permission tool answering `{"behavior":"deny","message":"…","interrupt":true}` ends the turn at once: the `tool_result` is the rejection, then `result {subtype: "error_during_execution", is_error: true, terminal_reason: "aborted_streaming", session_id, total_cost_usd}` (cost 0.0030 in the run) and exit code 1. The run wrote nothing. Resumed with "the owner allowed this call, run exactly it", the model made the identical `Bash` call and the file was written. `hostd`'s `claude::run` reads `is_error` as `claude: agent error` (`engine/claude.rs:75`): it needs a name for this end. |
| E3 | **codex.** `thread_id` is in the first event (`thread.started`). Killed while the hook slept: `~/.codex/sessions/…/rollout-*.jsonl` has the `function_call` and no output. `codex exec resume <thread_id> --json … "<prompt>"` continued: the request that went to the model carried the call with `function_call_output: "aborted"` and then the new prompt. A hook printing `{"continue": false, "stopReason": …}` did **not** end the turn (the model made a second request and answered): the only way to end a codex turn is to kill it. |
| E4 | **opencode.** `sessionID` is on every event from `step_start`. Killed inside the plugin hook: `opencode run --session <id> --standalone --format json` continued, and the history it sent held the call with the tool message `{"error":{"type":"aborted","message":"Tool execution interrupted"}}`. A plugin that throws gives the model an error it may work around, so the turn must be ended by hostd. |
| E5 | **omp.** In RPC mode `get_state` answers `sessionFile` mid-hold, but **the file does not exist yet**: a first turn killed while the extension held (SIGKILL, and SIGTERM too) left no session file at all; the second turn of a session killed the same way left the file with the new user message and not the assistant message that holds the call. With the extension answering `{block: true, reason}` and hostd sending the RPC `{"type":"abort"}` (`success: true`), the file was complete (user message, assistant `toolCall`, blocked `toolResult`). `omp --mode rpc --resume <file>` then continued, checked the work tree and made the call again. |
| E6 | The model re-issues the call it was told it may run. After a kill the model of claude, omp and codex first looked at the state (`cat` the target, `git status`), then made it: the resume prompt must say to check, as `resume_prompt` already does (`runner/recover.rs:30`). |

What hostd does today, from the code:

| # | Fact |
|---|---|
| H1 | A held call is an open prompt in memory (`AgentHub::open`, `agents/mod.rs:437`) awaited by the hook route for `CREWMATE_DECISION_WAIT` = 30 minutes (`agents/hook_server.rs:37`, used at `crew/approval.rs:905,989`). The wait is a chain, each link outliving the one inside it: hostd 30 min, the MCP client 30 min + 60 s (`crew/mcp.rs:43`), omp's extension +60 s and omp's handler limit +60 s again (`crew/engine/omp.rs:28-31`), a terminal agent's hook 1805 s. |
| H2 | The wait is **in memory**: `AgentHub::pending` is a map, `wait` removes the entry and announces `agent_approval_done` (`agents/mod.rs:490-512`). A restart loses it; `approval_records::sweep_at_start` closes the open `asked` line as `expired {reason: "restart"}` and remembers the call so the re-ask says "asked again after a restart" (`crew/approval_records.rs`, `crew/hub.rs:230`). `docs/crew.md:672`: "Pending tool approvals do not survive". |
| H3 | While held the task keeps its agent slot and, for claude and omp, the engine process and its tools (E1: 314 MB). The slot is the server-wide `max_agents` (`runner/slots.rs`), so four held calls stop every other crewmate's work (default 4). |
| H4 | `decide` has no way to end the turn: its replies are allow, deny or "nobody decided" (`Reply`, `crew/approval.rs:659-700`). The turn can be ended by `TurnCancel::fire` (`crew/engine/mod.rs:72-90`, kept in `CrewHub::turn_cancels`), which kills the process tree (`TurnProc`). |
| H5 | **Cards are already durable, and already time out at 2 hours.** A parked task (`park_task`, `runner/action.rs:171`) frees its slot (`conversation.rs:184`), is stored `waiting_action`, is put back in the queue front after a restart (`runner/recover.rs:100-110`) and waits again in `answer_action_turn` (`conversation.rs:85,149,382`); `wait_on` ends it after `TASK_TIMEOUT` = 2 hours (`runner/action.rs:143-166`, `runner/mod.rs:105`). The budget card (`runner/budget.rs`) and the W2 delegation card (`delegation/decide.rs`) are the same idea; the delegation card has no runner at all. |
| H6 | `session.json` is **per crewmate**, not per task (`store/mod.rs:1156-1172`, `CrewmateSession {session_id, session_file}`), saved after each turn (`runner/conversation.rs`, `Turn::run`). A first turn's session id exists only after the turn ends, and a crash loses it. |
| H7 | The tool-call journal records `start` before a call runs and `end` after (`crew/journal`); a call with no end is uncertain after a stop, and an external one parks the task on an `UncertainCall` card before the agent runs again (`runner/uncertain.rs:36`), but only when `task.resumed` is set. |
| H8 | `wall_minutes_per_task` counts run time only: the guard lives per turn, adds what the turn lasted when it drops and ignores time parked (`crew/budget/wall.rs`, test `the_time_a_task_waits_for_an_answer_is_not_run_time`, `tests/budget.rs:833`). Tokens and USD are recorded after a turn **returns** (`runner/conversation.rs`, `Turn::run`): a cancelled or killed turn records none. |
| H9 | `agents.json` carries `resume` for all four engines (`["--resume", "{session}"]` claude and omp, `["resume", "{session}"]` codex, `["--session", "{session}"]` opencode) and `atlas-core/src/agents.rs:135` requires the `{session}` token. hostd's headless engines already use them (`engine/claude.rs:34`, `engine/omp.rs:103`, `engine/codex.rs:29`, `engine/opencode.rs:16`). The terminal runner never resumes: "a terminal agent runs again from the start" (`runner/recover.rs:6-8`). |

## Exists

- **The decision and the record** (A5, #688): `decide` (`crew/approval.rs:780`), rails, policy, mode, grants, a person; the hold at `:896-1000`; `classify_pane` (`:742`) re-reads everything for a pane; a waiting call is decided again when the mode, the policy or a grant changes (`State::changed`, `:532-560`; the loop at `:991-1030`); `action_hash` and `approvals.jsonl` with `asked`, `decided`, `expired` (`crew/approval_records.rs`); `crew.approval.stale` for an answer that names another call.
- **A way to end a turn from outside** (`TurnCancel`), and a way to wait for a person with no process (cards, H5).
- **The pieces of a resume**: the session of every engine (H9), `resume_prompt` and the uncertain-call check for an interrupted task (`runner/recover.rs`, `runner/uncertain.rs`), the budget check before each later turn (`runner/budget.rs`), the slot taken again after an answer (`conversation.rs:403`).
- **A queue-neutral waiter for the answer**: `CrewHub::wait_action` and `answer_action` (`crew/hub.rs:355-370`), `crew_attention` listing approvals with `answer.via: agent_approve` (`crew/attention.rs:190-215`).
- **Clients that already answer a held call**: `apps/desktop/src/lib/crew/chat/ApprovalPrompt.svelte`, `apps/mobile/lib/features/agents/approval_banner.dart`, Telegram buttons carrying `req` and the hash (`crew/telegram.rs:364`), the voice path (`crew/voice_card.rs`), the relay (`crew/relay`).

## Missing

- A way for `decide` to say "end this turn, the call is held": a reply, an engine-side end for each of the four engines, and a runner that tells a suspension from an error, a cancel and a timeout.
- A prompt that outlives its waiter (H2) and a place that holds the call, its classification and the session pin across restarts.
- A resume turn: the answer becomes a prompt, and the call it allows is admitted once without asking again.
- Re-classification of a call that waited a day, and an expiry longer than the 30 minutes of the hook chain and the 2 hours of the card wait.
- The first token of the session, captured when the turn starts and not when it ends (H6), so a turn that never returns can still be resumed.
- Accounting for the part of a turn that was cut short (H8).

## Why

The live hold is the single biggest limit on unattended crews. A task that needs a person at 03:00 either finds nobody connected and is **denied at once**, so the agent carries on without the thing it needed (`docs/crew.md:310`, and the owner is told only that it was denied), or waits 30 minutes and is denied. Meanwhile it holds a slot and about 314 MB per held claude (E1) and dies with every restart (H2). The product the roadmap describes, a crew that works while its owner sleeps and asks in the morning (RFC scenarios; Q9's recommendation was to revisit once D2 existed, and D2 exists since #689), needs the wait to cost nothing and to outlive hostd.

The acceptance in the issue is the test of it: an approval answered after a day resumes the task, and no live process waits during the hold.

## The state machine

```text
                       call held, someone can answer
   running ─────────────────────────────────────────▶ running (live hold, as today)
      │                                                    │ answered within suspend_after
      │                                                    └───────────────────────────────▶ running
      │ held, nobody can answer now           suspend_after elapsed
      └───────────────┬───────────────────────────────────┘
                      ▼
                suspending   decide answers the hook "suspended", the turn ends (graceful, else killed after 10 s),
                      │      the slot and the process tree go, the card is stored
                      ▼
   waiting_action {approval} ── restart ──▶ waiting_action {approval}  (recovered, same expires_at)
        │            │   │
        │            │   └─ policy, mode or grant changed ─▶ re-classified: allow or deny settles it (audited)
        │            └───── expires_at ──────────────────────▶ failed  (error_code crew.approval.expired)
        │ agent_approve (allow | deny)
        ▼
   running again ── budget::before_turn ── slot ── resume turn on the pinned session ──▶ running … done
        (a budget card first if the day is used up; a cancel at any point ends it: cancelled)
```

`crew_run` phases need no new value: `running` to `waiting` when the card is stored, back to `running` (`crew/run_events.rs:106`). The crewmate is `needs_you` while the card is open (`docs/crew.md:1674`).

## What is persisted

**The card** (`TaskAction::Approval`, stored in the task record, `tasks.jsonl`, 0600 in the crewmate's hostd-owned directory):

```text
{kind: "approval", req, tool, tool_input, action_hash, hold: {rail?, rule?: {id, label, reason, scope}},
 mode, origin, created_at, suspended_at, expires_at,
 session: {engine, id?, file?}, code, reason}
```

- `req`, `tool`, `tool_input`, `action_hash`, `rail`, `rule`: what `agent_approval` carries today (`agents/mod.rs:437-490`, `approval_records::event_fields`), so a restart can show the same prompt again. `tool_input` is stored whole, as the event carries it, up to 256 KiB: a larger call (the write of a very large file) is **not suspended** and keeps the live hold (fallback). The exposure is that of the event today; every audit and client copy stays scrubbed as it is.
- `hold` and `mode` and `origin`: the classification as it was when the owner was asked, so the audit can say what changed and the card can say "this was held by rule X".
- `session`: the pin. claude `id` (from `system/init`), codex `id` (`thread.started`), opencode `id` (`sessionID`), omp `file` (from `get_state` after the abort). **Captured when the turn starts** from the first stream event (not from the final result, H6), stored in the card when the call is held and kept in `session.json` as before. `engine` is the engine kind: if the crewmate's engine kind changed while suspended, the pin is dropped and the fallback applies (below).
- `code` and `reason`: the stable machine word (`crew.approval.suspended`) and the English sentence, like every card (`UnattendedEngine`, `Budget`); clients word it in their language.

**`approvals.jsonl`** (A5, hostd-written, append-only): the `asked` line is unchanged; a `suspended` line (`{event, id, task, tool, action_hash, rule?, created_at, expires_at, suspended_at, engine}`), then `decided` (as today, plus `resumed_at`) or `expired`. `sweep_at_start` leaves an open `suspended` line open (it is recovered, not interrupted) and still closes an open live `asked` as `restart`. The file is capped at 1 MiB and trimmed to its newest half (`approval_records.rs`), which is why the card, not this file, is the source of truth for an open wait.

**The audit** (O1): `approval_suspended {task_id, req, tool, action_hash, rule?, engine, after_ms, why: "timeout_live" | "nobody_can_answer"}` and `approval_resumed {task_id, req, decision, waited_ms, reclassified: {changed, rule?}, ticket}`; `approval_decision` is written, as today, when the answer settles (`source`, `actor`, `device`, `rule`, `hash_bound`, `wait_ms` now the whole wait).

**What is never persisted**: the engine's conversation (the engine's own store holds it), a process, a socket.

## Suspending, engine by engine

`decide` reaches the hold, opens the prompt, records `asked` and waits as it does today. A third arm of the existing `select!` (`approval.rs:991-1030`) fires after `suspend_after`; `nobody can answer now` takes the same path at once instead of the immediate deny of `:927-955` (Q33). The path:

1. A per-task entry `Suspensions` (new, in `approval::State`) is created: from here every other call of this task that reaches `decide` is answered `deny, suspended` immediately and **not recorded as an approval** (a claude turn can hold several parallel calls; only the first becomes a request; the others are re-made by the model after the resume and decided then).
2. The prompt is **parked**, not removed: a new `AgentHub::park(prompt)` keeps the `pending` entry (so `pending_approvals()`, `crewmate_list.pending_approval` and `crew_attention` still show it) and hands its receiver to the suspension instead of ending the wait; it does not emit `agent_approval_done` (`wait` would, `agents/mod.rs:490-512`). The `agent_approval` event is re-sent with `suspended: true` so clients can say the agent is not running.
3. The task card is stored with `park_task`'s one write (state, card, `waiting_on`), the owner is told through the one notification path (`notify`, `needs_you`: Telegram, push) when no client was there to see the live prompt, and the hook gets its reply:

| Engine (measured, E) | Hook reply | Turn end | Session pin | Cost accounting |
|---|---|---|---|---|
| claude | `mcp__atlas__approve` returns `{"behavior":"deny","message":"Suspended: …","interrupt":true}` (`crew/mcp.rs:410-440`; E2) | claude ends the turn itself: `result` with `terminal_reason: "aborted_streaming"` and exit 1 | `session_id` of `system/init` and of the result | `total_cost_usd` of the result (E2); `usage` tokens were 0 in the run, so tokens of the cut turn are lost [measured] |
| omp | the extension returns `{block: true, reason}` (`engine/omp.rs:335`); hostd then writes the RPC `abort`, waits for the end, asks `get_state` (E5) | graceful, session file flushed | `sessionFile` | `message_end` usage already summed by `drive_rpc` for the finished messages |
| codex (after R16 routes its calls to `decide`) | the gate exits 2 with the reason | killed: `TurnCancel` (E3: `continue:false` does not stop it) | `thread_id` of `thread.started` | none until `turn.completed`; the cut turn records nothing |
| opencode (after R16) | the plugin throws the reason | killed: `TurnCancel` (E4) | `sessionID` | the steps that finished (`step_finish`) are in the stream |

If the engine has not ended the turn itself 10 seconds after the reply (a claude that ignores `interrupt`, an omp whose abort hangs), hostd fires `TurnCancel`. A new variant of the turn's end, `Suspended`, tells the runner this was hostd's own doing and returns the pin: it is not an `Err`, so none of `finish_task`, the failure notice or the reply guards run. The calls the turn left open are in the journal (H7): the resume runs the same check as a restart does.

## Resuming

After `park_task` the task's future, already `answer_action_turn` (`conversation.rs:382`), waits on the parked receiver with `expires_at` as its deadline (the deadline of `wait_on` becomes a parameter; cards other than this one keep 2 hours). On an answer:

1. **Settle**, the half of `decide` after `wait` (grants for `scope: task`, the `approval_decision` audit line, `approvals.jsonl` `decided`, the `ApprovalResolved` run event, the `Held` guard): moved out of `decide` into one function both phases call, so a live and a suspended answer are one code path.
2. **Re-classify** the stored call with `classify_pane` as of now (policy, mode, lineage restrictions, grants). `deny` ends it as a denial naming the rule, whatever the owner pressed (audited `source: policy`, `rule`); `Auto::Allow` or an `allow` rule settles it as an allow without the owner's word (the mode or policy changed to permit it); a hold by **another** rule than the one recorded asks again: the card is replaced and the expiry restarts. Only a hold by the recorded rule (or the recorded rail) accepts the owner's answer.
3. The runner moves the task to `running` (`answer_accepted`, `conversation.rs:395`), asks `budget::before_turn` (a budget card may park it first, with the approval already settled), takes a slot, and runs a turn on the **pinned** session. `resume` is the engine's own flag, rendered by the same code as a continued conversation (`engine/<kind>.rs`), with the pin in `TurnCtx` instead of `session.json`.
4. The prompt, for an allow (the owner's comment, if any, quoted as data, the same words the live path gives the agent):

   ```text
   The server paused your run while this call waited for the owner, and the owner allowed it:
     <tool> <summary of the input>
   Check the work tree first: it may have changed. Then run exactly that call, and continue the task.
   The owner said: "<comment>"
   ```

   For a deny the live message: "the owner denied this tool call: <comment>. Find a safer path, or ask the user." For an expired approval nothing resumes (decision 8).
5. A **ticket** `(pane, tool, action_hash, hold)` is created with the allow and consumed by the first `decide` of the resumed turn that matches it, before the grants and the person. It covers a hold only (never a deny, never a hold by another rule), is one-shot, and is void when the turn ends (`approval_ticket_unused` in the audit): a model that changes the call asks again.
6. `scope: task` installs the task grant at the resume, so its time to live (`grant_ttl_minutes`, A5) starts then and not at the hold; grants are in memory today and a restart forgets them (`approval.rs:535`), which is already the rule.

## Re-classification, in one table

| When | What is read | Effect |
|---|---|---|
| the policy, the mode, the crew's settings or a grant changes while suspended | `classify_pane` for each suspended approval (the live ones already do, `:991-1030`) | `deny` rule: denied now, audited with the rule; allow: settled now; hold: unchanged |
| the owner answers | the same, with the stored payload | as above, plus the other-rule rule (asks again) |
| the agent makes the call again | the full `decide` | a deny always wins; the ticket satisfies the recorded hold only |
| the lineage changed | the task's snapshot (`delegation/lineage.rs:46`) keeps the delegating crewmates' restrictions as of the delegation; the current files of the task's own scopes are read now | as the policy rows |

The hash binds **the call, not the world**: a `git push` allowed a day later pushes whatever the branch holds then. A5 says so and so does the card ("allowed at <time>"); an owner who wants a tighter bound sets a shorter `expires_hours`, and the resume prompt tells the agent to check first (E6).

## Expiry

`expires_at = created_at + expires_hours` (default 72, range 1 to 336), written once and never extended by a restart. The wait's deadline is the time left, so a recovered task does not get a fresh 72 hours. At expiry: `approvals.jsonl` `expired {reason: "timeout"}`, `approval_decision {decision: deny, source: timeout}`, the existing `approval_unanswered` event and notification (`approval.rs:1212`), the card is closed, the task ends `failed` with `error: "nobody answered the approval request in time (the call was not run)"`, `error_code: crew.approval.expired`. The upper bound of 14 days stays under claude's 30-day transcript retention (E1); a task whose session is gone resumes through the fallback below, never silently.

## Budgets while suspended

| Limit | During the hold | At the resume |
|---|---|---|
| `wall_minutes_per_task` | not counted: the guard lives per turn and the turn is over (H8) | a new guard, same total |
| `tokens_per_day`, `usd_per_day` | nothing spent | `budget::before_turn` first (`runner/budget.rs`): a day used up meanwhile parks the task on a budget card and the approval stays settled; the resumed turn records its usage |
| `tasks_per_day` | the task was counted at its start | not counted again (`budget::admit` runs once per start; a recovered card passes it, which `note_started` already tolerates) |
| a delegation's carve | nothing spent | `delegation::carve::exhausted` before the turn, as for any turn |
| the turn that was cut | claude records the cost the result reports (E2); omp records the finished messages; codex and opencode record only what their stream printed before the kill | the cut turn is under-counted by what the engine never reported: stated in the audit line (`usage: "partial"`) and in `docs/crew.md`, not estimated (Q16) |

The runner today drops a turn's usage when the turn returns `Err` (H8). `Suspended` is not an `Err`, so the usage that the engine did report is recorded before the card is stored; that change is part of this item and has its own test.

## Restart and rollback

- **hostd restarts while suspended.** The card is a `waiting_action` task with an action: `recover` puts it at the front of the queue (`recover.rs:100-110`), `run_one` passes the admissions, and `run_one_conversational` takes the `recovered_wait` path to `answer_action_turn` (`conversation.rs:85,149`). For an `approval` card it first registers the prompt again (`AgentHub::reopen`, which rebuilds the `pending` entry and the event from the card), so `pending_approvals()`, Telegram's old buttons and a phone that reconnects work. `restarts` is not incremented and the wait has no `reasked_after_restart`: nothing was interrupted. A restart **during the live phase** is today's: the prompt is lost, `asked` is closed as `restart`, the resumed task asks again (the A5 behaviour, `tests/approval_records.rs:262`).
- **A paused crew** (`crew_pause`) cancels running turns and holds queues. A suspended task has no turn to cancel: its card stays, an answer is accepted and recorded, and the resume waits for `crew_resume`. Q13's "cancel held approvals on pause" is about live waits and keeps its default.
- **A rolled-back hostd** (an older binary on the same data directory). `tasks.jsonl` is folded by id and a line the older `Task` cannot parse is kept aside (`store/tasklog.rs:237-250`, the `unknown` list that compaction rewrites): the task is read as its last parseable record, which is `running`. The older hostd then does what it does to an interrupted task: puts it back in the queue (`restarts` +1), resumes its session with "the server restarted" and the agent makes the call again, which the older hostd holds live (and, if it has A5, marks as asked again). **Nothing is lost and the cost is one live re-ask.** `approvals.jsonl` lines of unknown events are skipped by older readers. The new `approvals` object in the crew policy file is read by the new hostd only; an older one that rewrites the file through `crew_policy_set` drops it (the same way `grant_ttl_minutes` behaved) and the default applies. [INFERENCE for the old binary; the fold is read from code. Acceptance 10 runs the previous release's binary by hand against a copy of the data directory and puts the output in the PR.]

## Fallbacks: when the live hold stays

All of them keep today's behaviour exactly (30 minutes, a deny with the existing reasons) and say so: the `agent_approval` event carries `suspendable: false` and the card in a client does not promise a resume.

| Case | Why it cannot suspend |
|---|---|
| A terminal (PTY) agent | its agent is a REPL in a pty; hostd never resumes one (H9) and a hook waits in its process. It keeps its 1805 s hook chain. |
| An engine with `suspend: false` in `data/agents.json` | no resume, or no end of turn (a future engine; none of the four built-ins) |
| The pin is unknown | the stream never printed it and, for opencode, its plugin's own `session_id` is not a session made during that turn that no other task has (an engine that died at start, or a task that named another's session: `approval_session_refused`), or the crewmate's engine changed meanwhile |
| The call is larger than 256 KiB | it cannot be stored whole and re-classified |
| `approvals.hold: "live"` in the crew policy | the owner opted out |

A suspended task whose pinned session is **gone** when it resumes (retention, a deleted file, an engine that refuses the id) does not start a new conversation silently: the resumed turn's failure names it (`crew.approval.session_gone`), the task ends `failed`, and the owner's answer stays in the audit. The same prompt can be sent as a new task.

## What the owner sees

| State | Desktop | Phone | Telegram |
|---|---|---|---|
| held, live | the prompt as today, with its countdown | as today | the message with Allow / Deny |
| suspended | the same prompt, plus "The agent is not running. It continues when you answer", and the expiry as a date; the thread shows the card kind `approval` | same, in the Crew tab's "needs you" card | the original message stays valid; its buttons answer (A5's old-button path); a notice goes out when no client was there to see the live prompt |
| answered | "Allowed by <device>"; the task reads Running; the card keeps the answer | same | the existing confirmation |
| expired | the task is Failed with the named error; a Retry sends the same task again | same; push `failed` | the existing "unanswered" notice |
| old client | the neutral "update Atlas" row for the card, **and** the live `ApprovalPrompt` (the prompt stays in `pending_approvals`): it can still answer | same | n/a |

Desktop and Mobile parity is a contract here, not a follow-up: the `approval` kind renders in `TaskActionCard.svelte` and `action_card.dart` with the same words, and neither shows the approval twice (`crew_attention` lists a suspended approval once, as an `approval` item, and the `tasks_of` pass skips a `waiting_action` task whose card is `approval`, `crew/attention.rs:231`).

## DX and AX

- **Owner and client developers (DX).** There is no `atlas crew approve` and no `--json` approvals subcommand today: approvals are answered through the host protocol by the apps (`atlas crew --help` lists install, update, pause, login, pair and friends). R15 adds none: `agent_approve` and `crew_attention` are the machine interface and stay byte-compatible, their JSON gains `suspended`, `expires_at` (already there) and `suspendable`. A script that watches `crew_attention` sees an approval item last for days instead of minutes and must not read `age_s` as a failure.
- **The agent (AX).** The mode fragment (`approval::fragment`) gains one sentence for engines that suspend: "If a call is held for the owner, your run may end and continue later; you will be told what the owner decided." It goes with the first prompt of a turn like the rest. The resume prompt is the only message the agent gets about it.
- **The atlas MCP tool** `approve` (claude's permission tool, `crew/mcp.rs`) is the one MCP surface this touches: one more reply shape (`interrupt`). No tool is added to the crewmate's MCP server.
- **Audit lines** `approval_suspended`, `approval_resumed` (above) join the existing `approval_asked` and `approval_decision`; `crew-audit` filters by approvals see them without a change.
- **i18n.** User-visible: the card text and the expiry sentence on Desktop (`i18n/messages/crew/`), on the phone (`i18n/messages/mobile_crew_approval/`), the Telegram and push notices (`cmd_hostd`/notify keys through `atlas_i18n::t_in!`), the error `crew.approval.expired`. English plus pt-BR, `bun run i18n:check`. Never translated: `--json`, `agent_approval`, the audit, the resume prompt (agent text), `error_code`.
- **Linux, macOS, Windows.** No `libc`, no new platform code: the kill is `TurnProc`'s tree kill, the engines resume from their own stores, the pin is a string. Crew servers are Linux, but hostd compiles everywhere: the tests that spawn engines are `#[cfg(all(test, unix))]` like `engine_stop.rs`; nothing here needs `cfg` in the product code. The only paths are the engines' own session directories (`sessions_dir` in `agents.json`: `.claude/projects`, `.codex/sessions`, `.omp/agent/sessions`; opencode keeps a database), read by no one but the engine as the crewmate's user, under isolation too.

## Delegation (W2)

- A suspended **child** is a task like any other. The parent that delegated with `wait` has no process (its turn ended, `runner/delegated.rs`); its wait has its own `TASK_TIMEOUT` of 2 hours (`delegated.rs:64`), which would fail the parent while its child waits a day for the owner. While the child is `waiting_action {approval}`, the parent's deadline does not run: it moves to the child's `expires_at` plus the 2 hours of the follow-up. If the child expires, the parent gets the ordinary "child failed" follow-up.
- The **W2 delegation card** (`TaskAction::Delegation`, `delegation/decide.rs`) is another kind of hold and is not touched: no call is in flight, so there is nothing to suspend; it is durable already (H5). The two cards can both exist for one chain (parent card, child suspended) and each answers its own question.
- **Lineage binds the resume.** A child's call is re-classified with the restrictions its delegating crewmates had at delegation (`lineage::restrict`, `lineage.rs:46`) and the owner's files now. A suspended call of a child whose parent was deleted keeps its card; its lineage is the snapshot.
- Budgets: a child spends from its carve (`carve::spent`) only when its turn runs; nothing while suspended.

## R16 (wrapped codex and opencode)

R16 ([engine-wrapper.md](engine-wrapper.md) on its branch, #713) makes codex's and opencode's tool calls reach `approval::decide` through a `PreToolUse` hook and a plugin. R15 does not need R16 to be designed, but **codex and opencode suspend only once R16 has routed their calls**: until then they have no held calls to suspend (`can_ask: false`, `approval::can_ask`, `approval.rs:515`). When both are in:

- codex's hook (`atlas crew gate codex`, timeout 1890 s for the live chain) answers a suspension with exit 2 and the reason, and hostd ends the turn; a call the model makes in the gap is answered `deny, suspended` by the per-task `Suspensions` entry (Suspending, step 1), so no second request can start. The same hook exits fast, so the 90 s chain of timeouts the note describes is only the live phase's.
- opencode's plugin throws the reason; the floor of `ask` permissions makes any call the plugin did not decide fail closed, so the gap is closed by construction.
- R16's tally (`seen > decided`, `gate_bypassed`) must treat the call of a suspended turn as decided: the suspension, not an allow, accounts for it. The two notes' tests share one fake: a codex that runs the generated hook.
- The measured resumes (E3, E4) are what R16's engines need; the hold they replace is the codex hook that waits up to 30 minutes.

## Hostd changes

1. `crates/atlas-core/data/agents.json`, `agents.rs`: `suspend` (bool, default false) on an agent: `true` for claude and omp, `false` for codex and opencode until R16 routes their calls to `decide` (then it flips, with the kill path of E3 and E4); the registry test pins it, `bun scripts/gen-agents-dart.ts` regenerates the Dart and `scripts/agent-list.test.ts` keeps lists out of code.
2. `agents/mod.rs`: `AgentHub::park` and `reopen`; the event gains `suspended` and `suspendable`.
3. `crew/approval.rs`: `decide` split into `hold` and `settle`; the `suspend_after` arm; `Suspensions`, tickets and the parked re-classification in `State`; `Reply::suspended`.
4. `crew/approval_records.rs`: `suspended` and `resumed`; `sweep_at_start` keeps a suspended wait open.
5. `crew/store/mod.rs`: `TaskAction::Approval` and its card; nothing on `Task`; `store/run.rs` keeps `WaitingOn::approval`.
6. `crew/engine/{claude,omp,codex,opencode}.rs`, `engine/mod.rs`: the first-event session pin in `TurnCtx`/`TurnResult`, `TurnEnd::Suspended`, claude's `terminal_reason`, omp's abort, a `resume_with` pin that replaces `session.json` for one turn.
7. `crew/mcp.rs`: `tool_approve` maps `suspended` to `{behavior: "deny", interrupt: true}`.
8. `crew/runner/conversation.rs`, `action.rs`, `recover.rs`, `uncertain.rs`: the suspended end, the `Approval` branch of `resolve_action`, the deadline parameter of `wait_on`, the uncertain-call check on a resume that is not a restart.
9. `crew/runner/delegated.rs`: the parent's deadline while its child is suspended.
10. `crew/attention.rs`, `crew/notify`: one item per suspended approval, the notice text.
11. `crew/policy/rule.rs`, `handlers/policy.rs`: the `approvals` object `{hold?: "suspend" | "live", suspend_after_s?: 0..1800, expires_hours?: 1..336}` in `policy/approvals.json`, a file of its own, validated, read by `crew_policy_get` and written by `crew_policy_set` (phone scope `read` as for the other keys).
12. `protocol.rs`: the capability `durable_approvals`; `testdata/hostd/commands.json` does not change (no command).
13. Clients and i18n as above; `docs/crew.md` and `docs/pt-BR/crew.md` (Approvals, Tasks and approvals, Troubleshooting, the line "Pending tool approvals do not survive"), `source_sha` updated; a CHANGELOG line under `[Unreleased]`.

## Dependencies

- **A5 #688** (the record and the hash), **D1** (`Run.waiting_on`, the task link), **D2 #689** (the journal the resume reads), **W3 #692** (the budget checks), **W2 #694** (lineage and the carve), **N1** (the notice), **F1** (clients tolerate the new card kind): all merged.
- **R16 #713** for codex and opencode, as above; R15 is complete without it for claude and omp, which are the engines that can ask today.
- Nothing from R1 to R14. R14's hash chain would cover the new audit lines for free; R8's secrets broker is unaffected (the card holds a call, not a secret).

## Alternatives

- **Raise the live hold to a day.** Rejected: a restart still loses it (H2), the engine, its tools and 314 MB (E1) and a server slot stay held for a day (H3), and every link of the timeout chain (H1) must be raised and kept in order, each in a different program (hostd, the MCP client, omp's handler, the terminal hook). It does not meet "no live process waits".
- **Freeze the process** (cgroup freezer, `SIGSTOP`): the memory stays, a restart kills it, a day-old socket to the model API is dead anyway. Rejected.
- **Checkpoint and restore the process** (CRIU): not portable, not for a runtime with a JIT and TLS sessions. Rejected.
- **A new `TaskState::WaitingApproval`.** Considered, as D1 said F1 makes it possible. Rejected for this item: it touches every client's state switch and an older hostd's fold of `tasks.jsonl` turns the line into an unknown state, where a new **card kind** under the existing `waiting_action` degrades to the previous running record (above) and to a neutral row in old clients.
- **Keep the task `running` with only `waiting_on: approval`.** It is what the live hold shows, and it is a lie once there is no process: `recover` would resume it as an interruption and count a restart, `crew_run` would say `running`, and nothing says the slot is free.
- **Let the agent decide to stop** (an `ATLAS_ACTION` card the model writes). Not enforcement: the call the owner must see is the one the model made, not the one it chose to describe.
- **Deny and let the agent go on** (what a timeout does today). It is the failure this item fixes.
- **Durable interrupts with the engine's native mechanism** (the Claude Agent SDK's `canUseTool` with a pending request, AG-UI interrupts, [`research/study-ag-ui.md`](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/study-ag-ui.md) §2.7 and §10.3). These are the same idea inside one SDK process; hostd's engines are CLIs it spawns per turn, so the portable form is "end the turn, resume the session" (E1 to E5). R9's inbound AG-UI engine maps an AG-UI interrupt to this same card.

## Risks

- **A resumed model may not make the call again, or may do something else first.** The ticket covers only the exact call; any other call is decided normally, and the prompt says to check the tree (E6). Measured on four engines with scripted calls only; how well a real model follows it is [INFERENCE], and the answer is that it never gets more authority than the ticket.
- **Cost of a long hold.** The resumed turn re-reads the whole conversation; after the provider's cache has expired that is full price for the context. A live hold of 30 minutes pays it too, so the difference is only for answers under the cache's lifetime, which is why decision 1 keeps a live phase (Q32).
- **Tools the agent started die with the turn.** `drop(guard)` already ends the whole tree at every turn's end (`engine/omp.rs`); a dev server started earlier in the task does not survive a suspension, as it does not survive any turn. The prompt of a task that starts services already says so.
- **Cut calls.** A claude turn with parallel calls may have started an external call when `interrupt` or the kill came. It is in the journal without an end, and the resume's uncertain-call check parks the task on a card for the owner before the agent runs (H7): one more question, never a silent repeat.
- **Session retention.** claude deletes transcripts after 30 days by default (documented, not measured); the expiry maximum is 14 days. codex and opencode and omp: no automatic deletion observed [INFERENCE]. A missing session fails the resume by name (above).
- **The `interrupt` field is not in `claude --help`.** It works in 2.1.332 (E2). A claude that ignores it makes the deny an ordinary one; the 10 second backstop kills the turn, so the cost is a model that may start another call in that window, and every call it makes is answered `deny, suspended`.
- **Blocking the crewmate's queue for days** is a product choice (Q30), the same one every card makes today for up to 2 hours.
- **The task grants live in memory** (`approval.rs:535`) and a restart forgets them. A `scope: task` answer is installed at the resume, so it is not affected, but an earlier grant of the same task is gone after a restart of a suspended task. That is today's behaviour for any restart and is stated in the docs, not changed here.
- **The wait is for a person who may never come.** `expires_hours` bounds it and the notification policy (`needs_you`) is where nagging belongs; R15 sends no reminders.

## Acceptance

From the issue: **an approval answered after a day resumes the task; no live process waits during the hold.** Tests first, each red on `main` for the reason given. Real hostd and the fake-engine pattern of `tests/engines.rs`, `tests/engine_stop.rs` and `tests/omp_approval.rs` (`fake_omp.mjs`); time moves through the clocks tests already have (`State::skew_clock`, the budget clock), so "a day" costs milliseconds. The recorded wire shapes of E1 to E5 (claude's `interrupt` result and resume, codex's `thread.started` and `aborted` output, opencode's `sessionID`, omp's `get_state` and abort) are checked in as fixtures under `crew/engine/testdata/` so the fakes reproduce what the real engines printed.

1. **A day later** (`crates/atlas-host/src/crew/tests/durable_approvals.rs`, `an_approval_answered_a_day_later_resumes_the_task`; jobs `Rust (Linux)` and `Rust (macOS)`). A claude-shaped fake holds a `Bash` call, the clock passes the 120 s, the card appears, the clock passes 24 hours, `agent_approve allow` with the hash: the fake is started again with `--resume <pinned id>` and a prompt that names the call, makes it, the task ends `done`, the audit has `approval_asked`, `approval_suspended`, `approval_decision` (source `person`, `wait_ms` over a day) and `approval_resumed`. Red on `main`: the call is denied at 30 minutes with `source: timeout`.
2. **No live process waits** (`no_live_process_waits_during_the_hold`, the pid-file pattern of `engine_stop.rs:17-60`). While the card is open the engine's pid and its child are gone, `AgentSlots` is free (a second crewmate's task starts with `max_agents` 1), `crewmate_list` shows `needs_you` with `pending_approval`, and the runner still lists the task as the crewmate's running one (Q30). Red on `main`: the pids live.
3. **Restart during the suspension** (`a_restart_while_suspended_keeps_the_card_and_the_answer_still_resumes`, the `stop(client)` pattern of `tests/restart.rs`). The new daemon lists the same `req` in `pending_approvals`, `restarts` is 0, no `reasked_after_restart`, the same `expires_at`; the answer resumes. A restart in the live phase is unchanged (`approval_records.rs:262` still passes).
4. **Re-classification** (`a_deny_rule_written_while_suspended_denies_it_and_names_the_rule`, `a_mode_switch_to_bypass_settles_a_suspended_call`, `an_allow_whose_hold_rule_changed_asks_again`). A policy `deny` written with `crew_policy_set` ends the wait by itself with `source: policy` and the rule; `crewmate_set_approval bypass` settles it as an allow with `source: mode`; replacing the recorded `hold` rule with another one asks again and restarts the expiry.
5. **The ticket** (`the_answer_covers_only_the_call_that_was_shown`, `a_ticket_is_used_once_and_void_after_the_turn`). The resumed turn changes one argument: it is held again; the same call twice: the second is decided normally; `approval_ticket_unused` is audited when the turn never makes the call.
6. **Expiry** (`an_unanswered_approval_ends_the_task_with_a_named_error`, `expiry_does_not_restart_with_hostd`). `failed`, `error_code: crew.approval.expired`, `expired` in `approvals.jsonl`, the `approval_unanswered` notice once; the deadline after a restart is the time left.
7. **Budgets** (`a_suspended_task_runs_no_clock_and_spends_nothing` after `tests/budget.rs:833`, `the_resumed_turn_asks_the_daily_budget_first`, `a_cut_claude_turn_records_the_cost_its_result_reports`, `a_killed_codex_turn_records_nothing_and_says_so`). The wall clock does not move during the hold; a used-up day parks the resume on a budget card with the approval settled; the audit line says `usage: "partial"` where it is.
8. **Fallbacks** (`a_terminal_agent_keeps_the_live_hold`, `a_call_over_the_cap_keeps_the_live_hold`, `an_engine_with_no_suspend_keeps_the_live_hold`, `hold_live_in_the_policy_keeps_the_live_hold`; `atlas-core` `agents.rs` test pinning `suspend` on the four and `scripts/agent-list.test.ts`, jobs `Rust (Linux)` and `Repo scripts`). 30 minutes, the same replies, `suspendable: false` on the event.
9. **Delegation** (`a_parent_waiting_for_a_suspended_child_does_not_time_out`, `a_suspended_child_is_reclassified_with_its_lineage`, after `tests/delegation.rs`). The parent's deadline follows the child's `expires_at`; the child's resume meets the parent's deny rules.
10. **Rollback** (`a_task_line_an_older_hostd_cannot_read_leaves_the_running_record`, and by hand in the PR). The first folds a real tasks.jsonl written by this hostd with a test-local reader that lacks the card kind and asserts it falls back to the previous record (this pins the fold, not the old binary); the second runs the previous release's hostd on a copy of the data directory with a suspended task and puts the commands and output in the PR description.
11. **Engines** (`crew/engine/tests.rs` with the fixtures; `tests/omp_approval.rs` with `fake_omp.mjs` extended by the abort; `crew/mcp.rs` unit test next to `approve_behavior`). claude: `interrupt` reply, `terminal_reason: aborted_streaming` read as `Suspended` and not as `claude: agent error`; omp: block then abort then `get_state`; codex and opencode: the kill and the pin; claude ignoring `interrupt` is killed after 10 s.
12. **The real engines, locally** (`durable_real_engines.rs`, skipped with a message when the binary is absent, like `have_node`): E1 to E6 re-run against claude, codex, opencode and omp with the fake model servers. CI cannot run them (no engine binaries in the runners), so these are run by the author and the output is in the PR; the fixtures of the previous item are what keeps CI honest.
13. **Wire and clients** (`tests/payloads.rs` produces the `approval` card, the `agent_approval` with `suspended`/`suspendable` and the `crew_attention` item from the real code into `testdata/crew/` once #966 lands (today `apps/mobile/test/fixtures`); `bun run test` in `apps/desktop` and `flutter test` in `apps/mobile` read them; the caps test in `protocol.rs` pins `durable_approvals`; jobs `Desktop frontend + skills`, `Mobile app`). `commands.json` is unchanged. Both clients render the card, neither shows the approval twice, an unknown-card fixture from before still renders neutral.
14. **Text** (`bun run i18n:check`, job `i18n`; `bun scripts/changelog-lint.ts`). Strings in English and pt-BR; `docs/crew.md` and `docs/pt-BR/crew.md` with `source_sha`.
15. **Desktop and phone parity, seen** in an invisible instance (`bun run desktop:agent`, `.agents/skills/desktop-debug/SKILL.md`): a suspended approval on both, answered from each, after a hostd restart.
16. **Platforms.** `Rust (Windows, full workspace)` compiles and runs what is not `unix`-gated; `Rust (Linux, root tests)` runs the isolated crewmate case (the card, the pin and the resume as the crew user: the pin is read by hostd, the session by the engine).

## Questions this note adds

[open-questions.md](open-questions.md) Q30 to Q34 (the numbers this note took; Q22 to Q25 are R3's and Q26 to Q29 R1's). Q9 itself is answered by decisions 1 to 4 and its recommendation is updated there.

## As built (2026-12-09)

What the implementation settled, where it differs from the plan above:

- The suspended call is `TaskAction::Approval(Box<ApprovalCard>)` (boxed: it is larger than every other card). The code is `crew/runner/suspend.rs`; `decide` hands the call over (`suspend::begin`) and the runner parks the task after the turn (`suspend::after_turn`). A suspended task is a card, a watcher future and nothing else: no slot, no process.
- Q30: the task holds no slot, and the crewmate's other tasks run. A Git crewmate's suspended task keeps the main tree and a task that starts meanwhile gets a worktree of its own (`tree_taken`); a crewmate with no Git project holds its queue (`holds_queue`). The crewmate's `session.json` is released on suspension and the pin is the task's.
- Engines: `suspend` is `true` for claude and omp only. codex and opencode flip with R16, with the kill path of E3 and E4. `suspend_after_s` is at most 1800 (the live chain is 30 minutes).
- Tests (`crew/tests/durable_approvals.rs`, a fake claude that crosses the real hook route and ends its turn as claude does on `interrupt`, and the real generated omp extension loaded by `fake_omp.mjs`): a day later with a second task running meanwhile and no live process, the exact-call ticket, expiry, a deny rule written while suspended, a restart while suspended, omp's run and its resume, and the fold of a card kind an older reader does not know. The real-engine experiments E1 to E6 were run by hand for this note, not in CI (no engine binaries there).
- Rollback, measured by hand against a build from before this change (a hostd with policy files and without `approvals`; the installed alpha.28 has no policy files at all, so it is no test of this): with `approvals` as a key of `crew/policy/crew.json` that hostd refused the whole file ("unknown field `approvals`": every call waited for the owner under `policy.unreadable`, bypass included, and the file's own deny rule stopped applying): fail closed, but a rollback would have switched the crew's policy off. So it is not a key: `crew_policy_set {approvals}` writes `crew/policy/approvals.json` (the repository's rule 5, new configuration in a new file), and the same hostd then enforced the deny rule as before. Test: `setting_approvals_leaves_the_crew_policy_file_an_older_hostd_can_read`. The suspended task itself reads, on the older hostd, as its last parseable record (`running`), is resumed (`restarts: 1`) and runs the engine again: nothing lost, one resume while the answer was still open.

### What a suspended task keeps, and what ties a call to its turn (security review)

- **The repository's rules and the task's own worktree stay while the card waits.** The rules a repository's `.atlas/crew.yaml` adds live in memory for the task. A run that ends parked on an `approval` card no longer forgets them (`CrewHub` `approvals.kept`, checked where the worker cleans up), because a change of policy while it waits (a save, an allow for another task, a mode switch) decides the call again, and without the rule that held it Bypass would have allowed it with nobody asked. A worktree of its own (`concurrency` above 1, or a task that started while another held the crewmate's tree) is kept the same way, so the resumed run continues in it and the card's tree check compares the same files. Both go when the card ends with no resumed run (expiry, cancel: `suspend::release_kept`) or when the resumed run ends, as for any task. After a restart `reopen_all` reads the profile of the tree again and puts the rules back in force. What the task started in its tree (the dev stack) is still stopped at the park: nothing of it runs while it waits.
- **The owner's allow is about the files that were there.** The card records `HEAD` and a hash of the tree's contents. hostd hashes the files that `git diff --name-only HEAD` lists (whatever their size: a whole binary diff would be cut at the helper's 64 MiB and the tree could then never be verified), every untracked file that is not ignored, the files marked `skip-worktree` or `assume-unchanged` (git never diffs them; a sparse checkout has them by design), and the files the call itself names (the paths of its input and the words of its command, ignored files included, so a `.gitignore` of `*` cannot hide the script the call runs). It reads them itself: `hash-object` is not a subcommand of the helper that runs git as the crewmate. The read is on a blocking thread, never on a runtime worker, and it follows no link (no directory on the way that is a link is walked, and what a link points at counts for nothing; a link as the last part counts by its target text); a file over 8 MiB counts by size, time, inode and change time (the time can be put back by hand, the change time cannot), and a regular file hostd cannot read is no state, and one state costs at most 5,000 files and 256 MiB. A path git lists that is not a plain path under the tree, a state over the budget and one that cannot be computed are no state: they never equal another, the allow is void and the call is asked again. **That is the price of failing closed: a tree that large asks again every time.** hostd's own git runs with `core.fsmonitor` and `core.untrackedCache` off; the helper takes no `-c`. The check runs at the resume and again when the ticket is used; either mismatch voids the ticket (`approval_ticket_void`, `why: tree_changed` or `tree_changed_before_call`), and the call is held again like any other. **Not covered, and said so:** ignored files the call does not name (`node_modules`, `.env`), the shared `.git` (hooks, config), anything outside the tree, and the few milliseconds between the hook's answer and the tool running (a sibling of the same user can swap a file in that window).
- **A call is the call of one turn.** The crewmate's hook token opens the decision route for every pane of the crewmate, so a command of one task could post a call under the pane of another. Two layers: the task must have a turn running (`turn_cancels`; a pane of a task with no turn, or of no task, is refused), and each turn has a random secret that only its own engine and MCP server receive (`ATLAS_TURN_SECRET`, `engine::TurnCancel::for_turn`; claude passes its own environment to its stdio MCP servers, measured on claude 2.1.340 with a stub server that dumps its env, so the secret is in the engine's env only and in no file: the MCP config a sibling task of the same user could read names the hook token and the pane but not the secret; omp's extension reads it from its env too) and the route checks (`suspend::turn_is_calling`). A turn registered with no secret (a test's) needs none. **Limit, [INFERENCE]:** tasks of one crewmate run as one Linux user, and a sibling can read another process's environment (`/proc/<pid>/environ`) unless the host restricts it (`kernel.yama.ptrace_scope`, `hidepid`); the secret stops a task that does not look, not one that does. Binding the hook call to the process (#972) is the stronger layer and this one stays under it.
