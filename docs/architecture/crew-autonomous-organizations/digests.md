# Digests and value reports: what a crew did, from measured data only

Design note for [#701](https://github.com/codeatlasdev/atlas/issues/701) (R4), an item of the roadmap milestone "Roadmap: Atlas Crew autonomous organizations" ([#673](https://github.com/codeatlasdev/atlas/issues/673)). It builds on the notification path of N1 (#691), the budgets and usage accounting of W3 (#692), the run record (D1, #930) and the review object of W4 (#695). Same seven fields as every recommendation in [recommended-architecture.md](recommended-architecture.md). Code references are to `main` at `7f7fc720` (1.5.0-alpha.29 plus #953 to #965); `crew/` is `crates/atlas-host/src/crew/`. `[INFERENCE]` marks what was derived, not observed.

## Decisions

1. **One builder, two outputs.** A function `value::build(store, scope, window, live)` returns a **value report** (JSON). The command `crew_value {since, until?, scope?, id?}` and `atlas hostd --crew-value --json` return it as it is; the **digest** is the same report rendered as text and handed to `notify` as `Report{category: digest}` on a schedule. There is no second set of numbers: what the owner reads in Telegram is a view of what `--json` says, and a test compares them.
2. **A digest is a hostd job, not an agent turn.** It reads files hostd already owns, calls no model, spends no tokens and holds no agent slot. It runs from a ticker next to `notify::start` (`crew/notify/mod.rs`, `crew/hub.rs:246`), never through `runner::enqueue`.
3. **Absent means unmeasured, never zero.** Every figure carries the source it came from; a figure whose source does not record it is left out of the JSON (not `null`, not `0`) and out of the text. The JSON also lists, in `not_measured`, what the report never claims, so a consumer cannot mistake a gap for a result (section "What a digest may claim").
4. **No time-saved, no value in money, no productivity score.** Elapsed time of tasks is reported as elapsed time. A number of tasks is never multiplied by an estimate. Q78 asks whether an owner-entered baseline may ever enter; the default is no.
5. **Opt-in.** Nothing is sent until the owner enables a digest (Q75). The default policy of `notify` already says `digest` goes to Telegram only; turning a digest on is the owner's act, so a server that never does it receives exactly what it receives today.
6. **New files, never new fields.** Configuration and the record of what was sent live in `<hostd dir>/digests/` (`config.json`, `state.json`, `history.jsonl`), beside `groups/`. `crew.json`, `crewmate.json` and the policy files are not touched (the issue's rule; principle 5). A rolled-back hostd never reads the folder and loses nothing else.
7. **Delivery is N1's.** Channels, quiet hours, dedupe and rate come from the `notify` section of the crew policy (`crew/notify/policy.rs`). The digest adds no channel setting of its own and no second quiet-hours rule.
8. **Scope goes through one resolver.** `scope::members(&CrewStore, &Scope) -> Vec<crewmate id>` is the only place that turns a crew, group, team or crewmate scope into crewmates. The team arm calls R1's accessor (`team_members`, `team_of`; `organization.md` of PR #960, PR #960) and until that lands answers `crew.digest.unsupported_scope`. No stored report or file holds a team id other than the one the owner configured.
9. **Never in a prompt, never on an agent route.** A digest says what other crewmates did; text an agent reads is text it trusts (principle 1). The command is owner-only for `crewmate:<id>` connections (Q79).

## How this was measured

Everything below was read in `main` at the commit above; nothing was run against a live crew (no crew server data exists on this machine: `~/.atlas/hostd` holds only `scrollback`). The claims about what each store keeps come from its writer and its trim rule, and the acceptance tests (below) reproduce each one with real files.

### What is recorded today

| Signal | Where it lives (file:symbol) | Fields that matter | Kept for | What it supports | What it cannot say |
|---|---|---|---|---|---|
| **Tasks** | `crew/<id>/tasks.jsonl`, index `tasks.idx` (`store/tasklog.rs`, `CrewStore::read_tasks`, `append_task`) | `state`, `source`, `trigger_id`, `ts`, `started_at`, `finished_at`, `outcome` (`quiet`), `error`, `error_code`, `run.parent/depth/taint`, `started_by`, `origin` (GitHub repo, kind, number), `review`, `action` (the card a parked task waits on) | For ever: compaction keeps one full record per id ("history is never dropped, only superseded", `tasklog.rs` module doc). Deleted with the crewmate (`delete_crewmate_dir`) | Counts of done, quiet, failed, cancelled, parked, in progress for any window, exact; by source and by automation | Anything about a deleted crewmate. Task `started_at` is cleared and set again on a resume or a gate retry (`runner/gate.rs:295`, `runner/recover.rs:76`), so elapsed time is the span of the last run |
| **Usage** | `crew/<id>/usage.jsonl` plus `usage-<UTC day>.jsonl.gz` (`CrewStore::append_usage`, `store/usage.rs`, called once per turn in `runner/conversation.rs:368`) | `engine`, `ts`, `model`, `input_tokens`, `output_tokens`, `cache_read`, `cache_write`, `cost_usd`, `duration_ms` | The live file rotates at 1 MiB; 400 rotated files are kept (`USAGE_KEEP_ROTATED`), so years of use | Tokens and engine-reported cost per crewmate and per day, exact | **No task id** on a record: spend cannot be attributed to a task, only to a crewmate and a time. `Task.usage` holds only the last turn (`settle_reply` assigns `task.usage = usage`), so summing it undercounts any multi-turn task: the report never reads it. No terminal agent writes usage (`budget/mod.rs` doc: "records no usage"); codex reports no cost (`engine/codex.rs:93`, `reports_usd` false); claude, omp and opencode do |
| **Budget day** | `crew/<id>/budget-day.json` (`store/budget_day.rs`) | allowances raised today, `charged` (what delegated tasks spent from this crewmate's day) | One day, replaced next day | Not used: it is a limit's bookkeeping, not a history. Delegated spend is already in the recipient's `usage.jsonl`, so reading `charged` would count it twice |  |
| **Approvals** | `crew/<id>/approvals.jsonl` (`approval_records.rs`: `asked`, `decided`, `expired`) | `task`, `tool`, `rule`, `created_at`, `decided_at`, `decided_by {kind, id, device}`, `decision` | One file cut back to its newest half past 1 MiB (`MAX_BYTES`, `trim_to_tail`) | Counts of asked, decided by a person, by a policy rule or by the mode, expired; the wait of a person's answer is `decided_at - created_at`; exact while the file has not been cut | A cut is not marked: a reader cannot tell "no approvals before X" from "cut before X" |
| **Audit** | `crew/<id>/audit.jsonl` and `crew-audit.jsonl` (`crew/audit/mod.rs`) | `task_queued/started/finished {state, error, outcome}`, `trigger_skipped {reason}`, `task_dropped`, `budget_reached`, `budget_raised`, `approval_decision {wait_ms, actor}`, `tool_call` | 5 files of 1 MiB; older ones go to gz archives (100 kept) but `Audit::read` reads only the live files (`files_newest_first(path, keep)`). A busy crew's `tool_call` lines fill a megabyte quickly | Skipped starts and budget stops, which are recorded nowhere else | A week of a busy crew may be gone from the readable files |
| **Review** | `Task.review` (`store/review.rs`, built in `runner/review.rs`) | `pr_url`, `branch`, `files_total`, `additions`, `deletions`, `gate {ran, exit_code, command, heavy}`, `captures` | With the task | Pull requests **opened** by a task (from `gh pr create` output or the journal plus the branch's open PR, `runner/review.rs:168-197`), the gate's exit code, lines changed | Whether a PR was **merged**, closed or is still open: hostd never records it (no `merged` or `closed` is read anywhere under `crew/github` or `crew/triggers`). The gate is only what the profile names and the agent ran through hostd |
| **Attention** | `attention::list` (derived on every read, never stored) | cards, held approvals, `ask_user` questions, failed tasks with `since` and `age_s` | Live only | What needs a person **now**, with age | History: an entry is gone the moment it is answered |
| **Notification state** | `notify::State` (memory) | windows, held keys, per-crewmate rate | Memory only, lost at restart | Nothing for a report | |
| **Journal** | `crew/<id>/runs/<task>.jsonl` (`journal/`) | tool calls with class `read/write/external` | Per task | Not used in R4 (it is evidence for recovery, not for a summary) | |

### The two things that exist for digests and are not wired

- The category: `Category::Digest` has default channel Telegram and is held by quiet hours by default (`notify/policy.rs` `HOLD`, `Settings::channels`); `Body::None` is "what a digest carries; nothing builds one yet outside the tests" and is marked `#[allow(dead_code)]` (`notify/mod.rs`). The push kind `digest` is known by the relay (`services/push-relay/relay.go` `kindBody`: "Your crew has a summary") and by the phone (`PushKind.digest`, `apps/mobile/lib/core/push/push_payload.dart`); `Category::push_kind` maps to it.
- A reader of usage: `crewmate_usage` returns raw records (`handlers/tasks.rs:517`); the desktop sums input plus output tokens per crewmate in `apps/desktop/src/lib/crew/settings/usage.ts` (`usageTotals`), no cost and no crew-wide sum; the phone shows the same per crewmate (`crewmate_usage_screen.dart`). **Nobody aggregates across crewmates, across a window of the owner's choosing, or tasks with usage.**

### Defects and limits found, each one shapes the design

1. `usage.jsonl` has no `task_id`; a digest cannot say what one task cost, and says so (Decision 3). Adding the field is additive and cheap (`append_usage` knows the task through the runner), but it would only help future records and the digest does not need it for a per-crewmate figure. Not part of R4.
2. A multi-turn task's `Task.usage` is its last turn: the report reads `usage.jsonl` only.
3. Merge state is unknown to hostd. A digest that said "3 PRs merged" would be invented (Decision 3). It says "opened" from the record, and the state of each distinct PR is **looked up** when the report is built (see "Pull requests").
4. Elapsed time includes the time a task is parked on a card for a person (`run.waiting_on`), and `run.budget.wall_minutes` is the limit, not the time used (`store/run.rs`). The report says "elapsed", never "work time" or "agent time".
5. `approvals.jsonl` and the readable audit are cut by size without a mark. The report carries, per source, a `covered_from` and says "from <date>" when the oldest retained line is later than the window start and the crewmate is older than the window ("Coverage" below).
6. There is no deep link scheme to open a task in Desktop or Mobile (the only `atlas://` URIs are the dev-environment MCP resources, `crates/atlas-tui/src/mcp/resources.rs`). The links a digest can carry are external: pull request and issue URLs. Items that need a person are named by crewmate and task id, and the app's attention view (`crew_attention`) is where they are answered. Q75 notes a scheme as a later addition.
7. A crewmate's deletion removes its history; a report built afterwards for the same window differs. What was claimed when it was sent stays in `history.jsonl`.

## Exists

- **The numbers**: the table above. `CrewStore::read_tasks(id, limit)` (`store/mod.rs:1121`) returns clones; `read_usage(id, since)` (`:1259`) reads every rotated file; `budget::Day::of(ts, tz)` (`budget/mod.rs:199`) is the one place that turns a time and an IANA zone into a day edge, including 23 and 25 hour days; `budget::reports_usd(crewmate)` (`:305`) says whether an engine reports cost.
- **The path out**: `notify::notify(hub, Report)`; `Report{category, task_id, crewmate_id, crewmate, title, decision_required, key, body}` (`notify/mod.rs`); `text::single` renders `Body::None` as `r.title` and cuts at 4000 characters for Telegram (`notify/text.rs`); one push `{kind}` and nothing else, with a 30-second cooldown per crewmate and kind (`notify/state.rs` `push_allowed`).
- **Scheduling**: `schedule::parse_cron`, `next_fire_after`, `due_cron(cron, last, tz, now)` (`crew/schedule.rs`) return the occurrences owed, newest first, at most 10; `claims::Claims` makes an event a once-only claim on disk (`crew/claims.rs`, `Claims::at(path).claim(key)`, used by the gate and GitHub deliveries; the digest keeps its own file `digests/claims.jsonl`).
- **Scope**: `CrewStore::group_of_crewmate(id)` (`store/groups.rs:431`) and `Group` members; the default group has none and means "no group".
- **GitHub reads**: `GithubApi::rest_get(repo, path)` (`crew/github/api.rs`), a fake for tests (`crew/github/app/fake.rs`), `crew::proc::gh_output` which runs `gh` as the crew user with `no_window()`.
- **Attention**: `attention::list(hub)` for what needs a person now.
- **CLI that reads files without a daemon**: `atlas hostd --crew-export` (`crates/atlas-cli/src/commands/hostd.rs`), which `atlas crew export <ssh-target>` runs on the server; the same shape serves `--crew-value`.
- **Privacy rules** to keep: push carries a kind only (`PRIVACY.md`), what an agent wrote is passed on only through `Audit::scrubbed` and `delegation::text::clean_name` (`crew/delegation/text.rs:15`).

## Missing

- A builder that aggregates the signals above for a window and a scope, and states what it could not measure.
- A schedule for it, with a missed-run rule, a once-only claim, and a record of what was sent.
- The command, the CLI and the screens: no client shows a crew-wide summary.
- A way to look up the state of a pull request, bounded and honest about failure.
- The words (en and pt-BR) a digest says in Telegram.

## Why

N1 made every report reach the owner through one policy, and W1 made quiet runs reach nobody. The consequence of both is a crew that works alone and tells the owner almost nothing unless something breaks: "31 quiet runs and 12 done, nothing needs you" is not in any message. The acceptance of the issue is that a daily digest lists done, failed, quiet and needs-you counts with links, and that no figure is shown that the data does not contain. The second sentence is the hard half: the temptation in every report of this kind is "7 hours saved", "12 PRs shipped", "\$40 of work". Each of those is either an invention or a claim hostd cannot support today (defects 1, 3, 4). Principle 9 and RFC §22 already say measured numbers only; this note is where that rule meets real files.

## What a digest may claim

A figure appears only if the column "source" can produce it exactly. Otherwise it is absent, and the name of what is missing is in `not_measured`.

| Section | Figure | Source | Absent when |
|---|---|---|---|
| `tasks` | `done`, `quiet`, `failed`, `cancelled` finished in the window; `in_progress` and `parked` at report time; `by_source` (schedule, trigger, delegation, desktop, telegram, ...) | task log, by `finished_at` in `[from, until)` | never absent; a crewmate with no task has zeros, because the log is complete |
| `needs_you` | `now`: count, oldest age, by kind (`approval`, `question`, `card`, `budget`, `failed`) | `attention::list` | `live: false` (offline `--crew-value`): held approvals and questions live in the daemon's memory, so only parked cards and failed tasks from the log are counted and `needs_you.held_calls` is left out |
| `needs_you` | `decided` in the window: by person, by policy, by mode, expired; median wait of a person | `approvals.jsonl` | the file starts after the window start (`covered_from`) |
| `work` | `prs_opened` (url, repo, number, task, crewmate, `state`), `files_changed`, `additions`, `deletions`, `gate {passed, failed, not_run}` | `Task.review` of the window's tasks | tasks with no review (nothing to review): they contribute nothing and are not counted as "no PR" |
| `work.prs_opened[].state` | `merged`, `closed`, `open`, `unknown`, with `checked_at` | a lookup at build time (below) | lookup off or failed: `unknown`, and the digest text says "state not checked" |
| `spend` | `tokens` (input + output, cache apart), `turns`, and `usd` with `usd_turns` (the turns that carried a cost) | `usage.jsonl`, by `ts` in the window | a crewmate whose engine records no usage (a terminal agent): its row has no `spend`. `usd` is absent for codex; for a mixed crew `usd` is the sum of what was reported and `usd_turns` of `turns` says how much of the work it covers |
| `elapsed` | `sum_s`, `median_s`, `max_s` of `finished_at - started_at` for done and failed tasks | task log | a task with no `started_at` is left out and counted in `elapsed.unknown` |
| `skipped` | starts the gate skipped by reason, `dropped`, budget stops | audit | the audit's readable files start after the window start |
| `rows` | the above per crewmate, ordered by name | same | same |

`not_measured` always names at least: `time_saved`, `value_usd`, `task_cost` (no task id on usage), `pr_merged_without_lookup` when the lookup is off, and `work_time` (elapsed includes time parked). A consumer that wants one of these gets a name, not a guess. A test asserts the JSON has no key of these names anywhere in it.

**Coverage.** Each section carries `basis: {source, covered_from?}`. `covered_from` is set when the oldest retained line of a cut-by-size file is later than the window start and the crewmate was created before the window start; the text then says "approvals from 3 Dec" and the JSON says `partial: true`. The rule errs toward saying "partial": it never reports a count it cannot stand behind.

## Report shape

```json
{
  "version": 1,
  "generated_at": 1796800000,
  "live": true,
  "scope": {"kind": "crew"},
  "window": {"from": 1796713600, "until": 1796800000, "tz": "America/Sao_Paulo", "capped": false},
  "tasks": {"done": 12, "quiet": 31, "failed": 2, "cancelled": 1, "in_progress": 1, "parked": 1,
            "by_source": {"trigger": 40, "desktop": 5, "delegation": 3}},
  "needs_you": {"now": {"count": 1, "oldest_age_s": 10800, "by_kind": {"approval": 1}},
                "decided": {"person": 6, "policy": 9, "mode": 120, "expired": 0, "median_wait_s": 41}},
  "work": {"prs_opened": [{"url": "https://github.com/o/r/pull/812", "state": "merged", "checked_at": 1796799990,
                           "crewmate_id": "c1", "task_id": "t9"}],
           "files_changed": 31, "additions": 902, "deletions": 211,
           "gate": {"passed": 9, "failed": 1, "not_run": 2}},
  "spend": {"tokens": {"input": 1200000, "output": 90000, "cache_read": 8000000, "cache_write": 100000},
            "turns": 8, "usd": 3.4, "usd_turns": 5},
  "elapsed": {"sum_s": 9100, "median_s": 410, "max_s": 2600, "unknown": 0},
  "skipped": {"rate": 3, "budget": 0, "duplicate": 12, "dropped": 0},
  "rows": [{"crewmate_id": "c1", "name": "Ana", "tasks": {"done": 5, "quiet": 20, "failed": 1}, "spend": {...}}],
  "basis": {"tasks": {}, "usage": {}, "approvals": {"partial": false}, "audit": {"partial": true, "covered_from": 1796750000}},
  "not_measured": ["time_saved", "value_usd", "task_cost", "work_time"]
}
```

Keys are stable names; the human words are clients' (`--json` and the wire are never translated, AGENTS.md "User-visible text"). Every key not listed in the table above is additive for a later item (R2's `goals`, below).

## Cadence, windows and the digest job

- **Config** (`digests/config.json`, version 1): up to 8 entries `{id, name?, cron, tz?, scope, enabled}`. `cron` is the five-field expression every automation uses (`schedule::validate_cron`); `tz` an IANA name, UTC when left out (the rule of triggers, quiet hours and the budget day); `scope` is `{kind: "crew" | "group" | "team" | "crewmate", id?}`. Presets for the screens: **daily** `0 8 * * *` and **weekly** `0 8 * * 1`. Hand-edited garbage is not fatal: an entry that does not check is reported by `crew_digest_get` (`error`) and skipped, and nothing else is held because of it.
- **Window.** A digest covers `[previous occurrence, this occurrence)` of its own schedule, so consecutive digests tile time with no gap and no overlap. The first occurrence after enabling covers `[enabled_at, occurrence)`: no back-fill of history nobody asked for. `crew_value` takes any window the caller names; the digest job's window is the schedule's.
- **Ticker.** `digest::start(Weak<Hub>)` runs every 30 seconds, like `notify::start` and `triggers::start`. For each enabled entry it asks `schedule::due_cron(cron, state.last_period_end, tz, now)`; if anything is due it builds **one** digest for the newest due occurrence, whose window starts at `last_period_end`. After downtime of several days that is one digest, not one per missed day; a window longer than 7 days is cut to the last 7 and says `capped: true` (the text says "window shortened to 7 days"). This is the `run_once` rule of triggers (Q14) applied to digests.
- **Once only.** The digest takes a claim `digest:<id>:<until>` (`claims::Claims`) before it builds anything; the same claim twice builds nothing. Order: claim, build, append to `history.jsonl` (durably), `notify`. A crash between the claim and the send loses the Telegram message and never duplicates it; the report is in the history and the app lists it. `state.json` holds `{id: last_period_end}` and is written after the history line.
- **Paused crew, paused group.** `CrewHub::may_start` is for work; a digest starts none. A paused crew still tells its owner what it did before it was paused. Its numbers say `in_progress: 0` honestly.
- **Quiet digest.** A digest whose window had no finished task and nothing needing a person is **not sent** (`history.jsonl` records `sent: false, reason: "nothing"`). A crew that did nothing and a message that says "0 0 0 0" teach the owner to ignore the next one. Q75 has the default.
- **`history.jsonl`**: one line per occurrence, `{id, until, sent, reason?, report}` with the report **minus** `rows` older than the last 30 entries; cut back to its newest half past 1 MiB with `jsonl::trim_to_tail`, like `approvals.jsonl`. It is the only place a past claim is kept; counts are not recomputed later (defect 7).

## Delivery

- **Telegram.** `Report{category: Digest, task_id: "", crewmate_id: "", crewmate: "", title: <rendered text>, decision_required: false, key: "digest:<id>:<until>", body: Body::None}`. The default policy sends a digest to Telegram only and holds it during quiet hours (`HOLD = [done, digest]`), which is what an owner who set `22:00-07:00` expects: the 08:00 digest arrives at 08:00 and a 06:00 weekly one waits until 07:00. `notify` already dedupes by key, so a replay inside the window says nothing twice.
- **Push.** The owner opts in with `channels.digest: ["telegram","push"]` (the test of N1 does exactly that). A push is `{kind: "digest"}`: the relay's text is "Your crew has a summary", no count, no name. The 30-second cooldown applies per `(crewmate_id, kind)`; a digest has an empty crewmate id, so it is its own key and does not share a cooldown with a task's push.
- **Desktop and phone.** No push event: each app lists the digests (`crew_digest_list`) when its screen opens, and the Telegram message and the optional content-free push are how a digest reaches a person who is not looking. Desktop (Settings, Atlas Crew, Digest) shows the schedule, a preview and the digests made and can change them; the phone's Digests page (crew options menu) is read only. Both screens render the same report the text came from, not a different one.
- **Telegram text**, in the language of the machine running hostd (`TelegramBridge::lang`), keys `crew_telegram_digest_*` in `i18n/messages/crew_telegram/` (en and pt-BR). Layout (the English one):

```text
Daily digest · Atlas · 7 Dec 08:00 to 8 Dec 08:00
Done 12 · Quiet 31 · Failed 2 · Waiting for you now 1
Failed: Ana (nightly: crew.budget.wall_time), Bia (review: agent exited)
Waiting for you: 1 approval, oldest 3 h (Ana)
Pull requests opened: 3, 1 merged, 1 closed, 1 open
  https://github.com/o/r/pull/812
Gate: 9 passed, 1 failed, 2 not run
Tokens 1.3M; cost $3.40 from 5 of 8 turns
Approvals from 3 Dec only (older lines were cut)
```

  A section with no measured figure is not printed (no "Tokens: 0" for a crew of terminal agents). What an agent wrote (an `error`, a task title) is cut to 80 characters, its secrets scrubbed (`Audit::scrubbed`), control characters turned to spaces; the text never holds a prompt, a result or a reply (test below). The message is cut at 4000 characters with the JSON as the full record.
- **Links.** What exists: pull request URLs from `Task.review.pr_url`, and for a task that answered a GitHub issue or pull request, `https://github.com/<repo>/pull|issues/<number>` built from `Task.origin` (`GithubOrigin.repo`, `kind`, `number`). They are listed with the failed and the opened items. No link opens the app (defect 6); the digest names the crewmate and the card kind, and the apps' attention view is one tap away.

## Pull requests: opened, and what happened to them

`work.prs_opened` is read from the tasks of the window (`review.pr_url`), de-duplicated by URL. Their **state** is not a record hostd has (defect 3), so the digest asks GitHub: for each distinct PR, at most 25 per report, `GithubApi::rest_get(repo, "pulls/<n>")` through the crew's GitHub App installation token (`GithubApi::app_get`, `crew/github/api.rs`; never a `gh` login), one call at a time with a 5-second limit each, yielding `merged` (`merged_at` set), `closed`, `open`, or `unknown` when the call fails, no installation of the App covers the repository, or the repository is not one GitHub knows. The answer is stamped with `checked_at`. `digests/config.json` has `lookup: true | false` (default `true`); with `false` or offline `--crew-value`, every state is `unknown` and `not_measured` names `pr_merged_without_lookup`. Nothing is cached across reports (a state is a fact about a moment).

This is the one place a digest touches the network, which is why it is bounded, why failure degrades one word and not the digest, and why it runs off the notify path (the build is a task of its own, never inside `notify`).

## Scope, R1 and the goals link

- **Crew** (default): every crewmate on the server, a row each.
- **Group**: `group_list` members (`Group.projects` stays what it is, #804). A crewmate of the default group is in no group scope.
- **Team**: R1's `team_members(team_id)`; refused with `hostd.invalid_argument` (`field: "scope"`, `reason: "unsupported"`) until `organization.md` of PR #960 (not merged yet) is implemented, and the same function is the only code that changes when it lands (Decision 8). R1's decision 5 (a dangling reference reads as absent) applies: a team with no readable file has no members and the digest says `reason: "not_found"`, never an empty success.
- **Crewmate**: one row, no `rows` array.
- **R2, goals (#700, later).** A goal carries a cadence and posts progress with linked task ids (`goal_update`). The digest builder is a list of section producers (`tasks`, `needs_you`, `work`, `spend`, `elapsed`, `skipped`); R2 adds `goals` as one more producer that reads R2's history and reports each goal's measured metric against its target and the task ids linked to it. The wire field is an optional `goals` array, absent while no goal exists, so R4 ships nothing that R2 must undo, and R2's review cadence stays a schedule trigger through the gate, not a second digest ticker. A goal's "value" is whatever the goal's own metric says, measured by its own evidence; this note adds no value to it.

## Wire

All additive under `PROTO = 2`, behind one capability `crew_value` in `info.caps` of a crew server (`protocol.rs`, the list that holds `crew_notify`, `crew_run_events`).

| Command | Args | Reply | Phone scope |
|---|---|---|---|
| `crew_value` | `{since, until?, scope?, id?, lookup?}` | the value report | `read` (counts, names and URLs; no tool input, prompt or reply) |
| `crew_digest_get` | `{}` | `{digests: [{id, name, cron, tz, scope, enabled, next_fire, last_period_end, error?}], lookup}` | `read` |
| `crew_digest_set` | `{digests?, lookup?}` | the same as `crew_digest_get`; the file is checked as a whole (`hostd.invalid_argument {field: "digests"}`) | none: refused like `crew_policy_set` (`mobile/mod.rs:620`): where a digest goes is the owner's |
| `crew_digest_list` | `{limit?, before?}` | `{entries: [{id, until, sent, reason?, report}]}`, newest first | `read` |

Every command has an entry in `testdata/hostd/commands.json`, an arm in `mobile::required_scope`, one in `lab/mod.rs`, and the client lists in `client.rs` (`crew_value` is a long call: it reads every task log and may ask GitHub) and `server.rs`; the four are refused for a `crewmate:<id>` connection with a plain "only the owner" refusal (like `crew_policy_set`), and a phone is refused `crew_digest_set`. A bad argument is `hostd.invalid_argument` (`field: "scope"` with `reason` `invalid`, `unsupported` (teams, before R1) or `not_found` (a deleted group or crewmate is never an empty success); `field: "since"`, `reason: "window"`; `field: "digests"`). No new reply code, so no client table changes. The fixtures the clients read come from the real serializer (`UPDATE_FIXTURES=1`), never by hand.

**Old and new.** An older client ignores the push and the cap. An older hostd lacks the cap: the screens hide. A newer client against an older hostd still shows everything else.

## Hostd changes

- `crew/digest/` (new): `value.rs` (the builder; sections as producers), `scope.rs` (the one resolver), `config.rs` (the file, its check), `job.rs` (ticker, claim, history), `text.rs` (rendering, Telegram strings via `t_in!`), `handlers.rs` (the four commands).
- `store/tasklog.rs`: one read-only method, `CrewStore::scan_tasks(id, f)`, walking the index without cloning the log (the builder reads every task of a crewmate; `read_tasks(usize::MAX)` clones them all). `store/usage.rs`: `read_lines_since(dir, since)` skips rotated files whose UTC day is before the window (`rotated_name` is the newest record's day, so a file older than the window's first day holds nothing in it).
- `notify/mod.rs`: `Body::None` loses its `#[allow(dead_code)]` (a digest is the thing it was kept for); `Report::digest(id, until, title)` joins the other constructors. No other change to the policy, the state or the transports.
- `events.rs`, `protocol.rs`, `mobile/mod.rs`, `lab/mod.rs`, `client.rs`, `server.rs`, `testdata/hostd/commands.json`: the commands and the push.
- `crates/atlas-cli`: `atlas hostd --crew-value [--since 24h|7d|<unix>] [--until <unix>] [--scope crew|group:<id>|crewmate:<id>] [--no-lookup]` prints the report as one JSON object, reading the files directly (no daemon needed, `live: false`; with the daemon running, `atlas crew value <ssh-target>` asks it through the socket and gets `live: true`); `atlas crew value <ssh-target> [--since …] [--scope …] [--json]` runs it on a server over the existing SSH path (`Remote`), prints the digest text by default and the JSON with `--json`. Text through `atlas_i18n::t!`.
- No change to `runner/`, `approval.rs`, `budget/`, the task log's format or `crew.json`.

## Desktop and phone

- **Desktop**: Settings → Atlas Crew gains **Digest** next to the notification policy: cadence presets (daily, weekly, off), time, zone, scope (crew, a group, a crewmate; team once R1 lands), "look up pull request state", a **Preview** (`crew_value` for the last 24 hours or 7 days, the same report the digest sends, with `not_measured` shown as "not measured: time saved, value in money"), and the list of past digests (`crew_digest_list`). A digest arrives as an entry there and as a system notification when the owner has the app's notifications on.
- **Phone**: a **Digests** page from the Crew tab (the list and one digest, read-only; a phone sets nothing, Q79 notes why). The report screen is an outline (sections, rows by crewmate) with the same wording keys as the desktop.
- Both gate on `crew_value`; both show absent figures as absent (a missing `spend` is not "0 tokens"). i18n: `i18n/messages/crew/` for the screens and `i18n/messages/crew_telegram/` for the text, en and pt-BR (`bun run i18n:check`); `docs/pt-BR/crew.md` with `source_sha`.

## Dependencies

- **#691 (N1)**: `notify`, `Category::Digest`, quiet hours, dedupe. Merged (#941).
- **#692 (W3)**: usage accounting and `reports_usd`. Merged (#944). R4 reads `usage.jsonl`, not the budget's counters.
- **#690 (W1)** quiet outcome (`Task.outcome`); **#695 (W4)** `Task.review`; **#696 (N2)** `crew_attention`, the cap pattern for pushes. All merged.
- **R1 (#698, PR #960)**: the team scope only. Not a blocker; the arm is refused until it exists.
- **R2 (#700)** and **R3 (#699)** build on this, not the other way round.
- Nothing in the runner: files, one ticker, one builder, one report type already in the notifier.

## Alternatives

- **An agent writes the digest** (a scheduled turn that summarizes): costs tokens each day, depends on a model's account of its own work, and cannot be tested for "no invented figure". The issue says no agent turn.
- **Digest as a trigger kind** (`TriggerKind::Digest` on a crewmate through the gate): the gate is for starting tasks; a digest starts none, and a trigger belongs to a crewmate where a digest belongs to a scope. R2's review cadence is a trigger because it does start a task.
- **Settings in `crew.json`** or in the policy file's `notify` section: the issue's rule and principle 5. The notify section also has `deny_unknown_fields`, so a field there would make the **older** hostd fail to read the section (it reports `notify_error` and uses defaults): the very breakage the rule is about.
- **Reuse the budget's counters** (`DayState`): they exist for limits, are one day deep and rebuild from the same files; a window of a week needs the files.
- **Add `task_id` to usage first** and report per-task cost: right, later, additive; a digest does not need it and R4 must not wait for a change to the hot path of every turn.
- **Record PR merge state from GitHub webhooks** (`pull_request` is already in the App's events, `github/app/manifest.rs:35`): needs a store, a claim per delivery, a correlation to the task by `pr_url`, and only works for installs with a webhook. The lookup is a read at report time with no new state. Q77 asks which the owner wants.
- **A "time saved" figure with an owner-entered baseline per automation**: possible; it multiplies a guess by a count and puts the product beside measured numbers. Not in R4 (Q78).
- **Send a digest even when nothing happened**: reassuring once, noise after a week.
- **One message per crewmate**: a crew of ten sends ten messages and defeats the rate limit; one message with rows by crewmate, and a per-crewmate digest configured as a separate entry.
- **Aggregate on the client** from `crewmate_tasks`, `crewmate_usage`: each client reimplements the counts (the desktop's `usageTotals` is one already), and Telegram has no client.

## Risks

- **A figure that looks like a claim it is not.** "12 done" counts tasks, and one change can be two tasks (a delegation's recipient finishes its own). `by_source.delegation` is in the report and the text says "(3 delegated)" when non-zero. The words in every client are "tasks", never "changes" or "features".
- **Elapsed read as effort.** It includes time parked on a card. The key is `elapsed`, `work_time` is in `not_measured`, and the text says "elapsed".
- **Spend attributed to a window by turn time, tasks by finish time.** A task that runs across midnight is counted on the day it ends and its turns on the days they ended. Stated in the docs; they are separate sections.
- **Retroactive change.** Deleting a crewmate lowers every later report for the window. The history keeps what was sent (defect 7); the docs say so.
- **PR lookup leaks or stalls.** Only repository and number of PRs the crew itself opened go to GitHub, with the crew's GitHub App installation token (`GithubApi::app_get`), never a `gh` login: on a Mac that login is the owner's own. A repository no installation covers is `unknown`. Bounded to 25 per report, 5 seconds each, off with `lookup: false`. It runs as its own task: a slow GitHub delays the digest, never `notify`.
- **Coverage heuristics say "partial" when complete.** A crewmate with one approval a week and a window older than its oldest line reads partial. Safe, slightly noisy; the heuristic can be replaced by a mark written at trim time without a wire change.
- **Quiet hours hold a digest** past the next one's time (a weekly held across a Monday digest): `notify` delivers one message per key, and the keys differ, so two arrive. Acceptable and visible.
- **Cost of the scan.** One pass over each crewmate's task index plus the usage files from the window's first day. Measured at implementation on a 100-crewmate, 100k-task fixture; the budget is under one second for a daily window on the test machine. The builder holds no lock across files.
- **Clock and zones.** Window edges use `budget::Day::of`, so 23 and 25 hour days and a zone that skips midnight behave as the budget day does; a test pins them.
- **Rollback.** An older hostd does not read `digests/`, does not know the command or the push, and loses no other file. It also sends no digest, which is the only effect. `atlas hostd --crew-value` on an older binary is refused by clap; `atlas crew value` says "update atlas on the server" the way other new flags do.
- **Windows, macOS, Linux.** Pure Rust over files, jiff zones (`atlas_core::time`) and the App's HTTP client. No `libc`, no Unix-only call; the module has no `cfg(unix)`, so the Windows type-check of the PR compiles it (AGENTS.md "Platform code").

## Acceptance

Each is a test in a real hostd with fake engines and a real store (`crew/tests/digest.rs`, unit tests next to `crew/digest/`), red on `origin/main` because nothing of it exists. Fixtures for the contract are written by the serializer (`UPDATE_FIXTURES=1`).

- **Counts match the log.** A crew with 3 done, 4 quiet, 2 failed, 1 cancelled, 1 parked and 1 running task (a mix of sources, one delegated) yields exactly those numbers in `crew_value`, by crewmate and in total, and the text lists the same. `tests/digest.rs::counts_match_the_task_log`.
- **The daily digest has done, failed, quiet, needs-you and links.** The Telegram text of the same crew contains the four counts, the PR URL of the task that opened one and the GitHub URL of a task that answered an issue, and one line per failed task (at most 5, then "and N more"). `digest::the_text_has_the_four_counts_and_the_links`.
- **No figure the data does not contain.** (a) A crew of terminal agents has no `spend` key and the text no "Tokens" line; (b) a codex crewmate has tokens and no `usd`, and a mixed crew reports `usd_turns` of `turns`; (c) a task with no `started_at` is in `elapsed.unknown`, not in `sum_s`; (d) the JSON has no key named in `not_measured` anywhere, at any depth; (e) with `lookup: false` every PR state is `unknown`. `digest::absent_data_is_absent_not_zero`, `digest::the_report_never_names_what_it_does_not_measure`.
- **Usage is a window of records, not tasks' last turns.** A three-turn task whose first two turns left records and whose `Task.usage` is the last one reports the sum of all three; two rotated gz files and a live one are summed, and a file older than the window is not opened. `digest::spend_sums_usage_records_across_rotation`.
- **Elapsed and the approvals are honest about gaps.** A task parked on a card for an hour is elapsed, and `work_time` stays in `not_measured`; an `approvals.jsonl` cut by `trim_to_tail` makes the section `partial` with `covered_from`; a file with no lines is a complete zero. `digest::approvals_say_when_the_file_was_cut`.
- **Windows tile and respect zones.** Two consecutive occurrences cover `[a, b)` and `[b, c)` with each task finished at exactly `b` in the second; a `America/Sao_Paulo` daily across a clock change and a `Europe/London` one at 23 and 25 hours; hand-edited bad cron or tz is reported by `crew_digest_get` and does not stop the others. `digest::windows_tile_across_a_clock_change`.
- **Cadence survives restarts and downtime.** Hostd restarts at the due time: one digest, not two (claim `digest:<id>:<until>`); hostd off for four days: one digest on boot with a window from the last period end; off for ten: `capped: true` with 7 days; a crash between the claim and the send leaves the digest in `history.jsonl` and sends none twice. `digest::a_restart_neither_repeats_nor_loses_a_period`.
- **Nothing happened, nothing sent.** A window with no finished task and nothing needing a person writes a history line with `sent: false` and delivers no Telegram message and no push. `digest::an_empty_window_sends_nothing`.
- **Delivery is N1's.** Default policy: Telegram only; quiet hours `22:00-07:00` hold a 06:00 digest until 07:00 and not an 08:00 one; with `channels.digest: ["telegram","push"]` the push body is exactly `{kind: "digest"}`; a `needs_you` report during the same hours is not held (the existing N1 tests keep passing). `digest::delivery_follows_the_notification_policy`, `tests/notify.rs`.
- **Privacy.** A task whose prompt, result and reply contain a recognizable secret and a long text produces a digest whose text contains neither the secret, nor any prompt, result or reply text; titles and errors are cut and scrubbed. `digest::the_text_never_carries_a_prompt_or_a_result`.
- **Scope.** A group scope counts only its members; a crewmate in the default group is in none; the team scope is refused with `hostd.invalid_argument` (`field: "scope"`, `reason: "unsupported"`) until R1 lands (then the same test asserts `team_members`); a deleted group is `crew.digest.scope_not_found`, never an empty success; a structural test asserts no other file under `crew/digest/` calls `group_of` or a team accessor (the one-resolver rule, like `tests/structure.rs`). `digest::scope_resolves_through_one_function`.
- **Pull request state.** With the fake `GithubApi`: a merged, a closed, an open and a failing lookup give `merged`, `closed`, `open`, `unknown` with `checked_at`; 30 distinct PRs make 25 calls; a lookup that hangs is cut at the limit and the digest still goes out. `digest::pull_request_state_is_looked_up_and_bounded`.
- **Owner only; wire.** A `crewmate:<id>` connection is refused all four commands; `mobile::required_scope` returns `read` for the three reads and refuses `crew_digest_set`; every command is in `testdata/hostd/commands.json`. `digest::only_the_owner_reads_or_changes_digests_and_a_phone_only_reads`, the `mobile` scope tests, `bun run check`'s commands-contract job.
- **New files only; rollback.** After `crew_digest_set` and a digest, `crew.json`, every `crewmate.json` and the crew policy file are byte for byte as before; a hostd that rewrites those the way a rolled-back one does leaves `digests/` untouched. `digest::config_lives_in_its_own_files`.
- **CLI.** `atlas hostd --crew-value --since 7d` on a directory of real files prints the same report as the socket command except `live: false` and the missing live-only keys; `atlas crew value … --json` prints it; the text path is translated and the JSON is not. `crates/atlas-cli/tests/crew_value.rs`.
- **Clients.** The desktop Digest settings and the phone's page render the serializer's fixtures (a full report, a terminal-only crew, a partial one), show an absent figure as absent and `not_measured` as words; an older desktop or phone build keeps working (F1); a server with no digest looks as before (`bun run test` in `apps/desktop`, `bun run mobile:check`, a UI instance of my own, never on the user's screen).
- **Text and docs.** `bun run i18n:check` (en and pt-BR for Telegram and the screens); `docs/crew.md` section "Digests and the value report", the command table, `docs/pt-BR/crew.md` with `source_sha`; a `CHANGELOG.md` line and `bun scripts/changelog-lint.ts`; the Windows type-check (`atlas-windows-check`) because the PR adds a module under `crates/atlas-host`; `bun run dup` at or below 1.5%.

## Implementation order (after the go)

1. Tests first (red): the builder and its refusals against real files (`crew/digest/` unit tests and `tests/digest.rs`), the contract fixtures from the serializer, the CLI test.
2. `scan_tasks`, `read_lines_since`; `crew/digest/{value,scope,config,job,text,handlers}`; `Report::digest`; the four commands, the push, the cap, the phone scopes, `client.rs`, `server.rs`, `lab/mod.rs`, `commands.json`.
3. `atlas hostd --crew-value` and `atlas crew value`.
4. Desktop settings and list, phone page, i18n en and pt-BR.
5. Docs, pt-BR, CHANGELOG; the checks above, `atlas work run --heavy` for cargo, the Windows type-check, one visual pass in an invisible desktop instance.

## Revisions after the go (2026-12-09)

The maintainer accepted Q75, Q76, Q78 and Q79 as written and Q77 with one change, and asked that the cheap measurement gaps be closed in the same PR. What changed from the text above, and where the text above is out of date:

- **Q77, pull request state.** Asked through the crew's GitHub App installation token only (`GithubApi::app_get`, default "no installation covers this repository", overridden by `Routed`); never the `gh` login. Same cap (25) and `unknown` on any failure.
- **Gaps closed here** (each with a test that fails without it): (1) `Task.usage` is the sum of the task's turns (`UsageRecord::add` in `runner/conversation.rs`); a task that ended before keeps its last turn. **Budget enforcement never read that field** (it reads each turn as it ends, `budget::record_usage`, and the carve of a delegated task, `delegation::carve::spent`), so no limit was ever miscounted and no separate fix PR was needed; the only reader was the desktop reply footer, which now shows the task's total. (2) Every `usage.jsonl` line written for a turn carries `task_id` (`append_usage_of_task`); older lines have none. (3) `Task.waited_s` and `waiting_since`: seconds waiting for a person (a card, a held call, an `ask_user` question), counted where the log writes a task (`store/waiting.rs`, `TaskLog::push_task`) so every path that parks or releases a task is covered and the runner's stale copy cannot undo a count. `waited_s` is absent for a task that began before it existed: measured and zero are different. `work time = elapsed - waited_s` is shown as `elapsed.waits`; the wait for a delegated task stays in it. (4) A cut `approvals.jsonl` starts with `{"event":"cut","at":<ts>}` (`jsonl::trim_to_tail` writes it), so `partial` is exact from now on; a file cut before this version has no mark and is called possibly cut when it is over 512 KiB. (5) The readable audit needs no mark: its lines are numbered, and `seq` above 1 on the oldest readable line says older ones were archived (`Audit::oldest`).
- **Closed by design, so the table of defects above is partly history:** defect 1 and 2 (usage has a task id, the task's field is the total) and defect 4 (elapsed is no longer all that is known) and defect 5 (the cut mark).
- **No `crew_digest` push event** (see Delivery): the apps list when their screen opens.
- **Order in the job**: the period is claimed, `state.json` advances, then the report is made and written to `history.jsonl`, then told; a crash after the claim loses the message and never repeats it.
- **Errors** are `hostd.invalid_argument` and a plain owner-only refusal, not new `crew.digest.*` codes.

## Questions this note adds

Q75 to Q79 in [open-questions.md](open-questions.md), each with the answer this note builds if nobody decides.
