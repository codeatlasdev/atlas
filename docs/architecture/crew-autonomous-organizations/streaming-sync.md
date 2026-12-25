# Streaming replies and revisioned sync for clients

Design note for [#709](https://github.com/codeatlasdev/atlas/issues/709) (R12), an item of the roadmap milestone "Roadmap: Atlas Crew autonomous organizations" ([#673](https://github.com/codeatlasdev/atlas/issues/673)). It builds on N2 (#696, merged: `crew_run`, `crew_run_since`, `push_wants`, `crew_attention`) and is the stream model R10's AG-UI projection ([#707](https://github.com/codeatlasdev/atlas/issues/707)) reads. Same seven fields as every recommendation in [recommended-architecture.md](recommended-architecture.md). Code references are to `main` at `70faac47`; `crew/` is `crates/atlas-host/src/crew/`.

## Decisions

1. **One stream model for a task: `crew_run` (numbered events) plus `crew_text` (the reply's text as it is written).** N2's `crew_run` stays exactly as it is: typed events with a gap-free `seq`, stored, resumed by `crew_run_since`. Text does **not** take a `seq` (rule 2). A client, the phone, the desktop, and later R10's SSE endpoint and R9's inbound engine all see the same two things; nothing is a second copy of the other.
2. **Text is its own ordered channel inside the stream, keyed by `(message_id, offset)`, not by `seq`.** Three reasons, each measured below. (a) `seq` has to be the same for every client of a task, and a client that asked only for `crew_run_events` (an alpha.28 build) must not see a gap where a delta it does not get would have been, or it reads `crew_run_since` after every event. (b) At the 12 characters per delta the engines emit, deltas would take the 512 KiB events file in minutes and stop the tool rows from being stored. (c) A delta is idempotent by position: a client that holds `n` characters of a message and gets a chunk at `offset == n` appends it, `offset < n` trims the overlap, `offset > n` has a hole and reads `crew_text_since`. Order against the numbered events is `after_seq` on every chunk: the newest `seq` when it was written, so `(after_seq, message_id, offset)` is a total order.
3. **hostd holds the text of a running task in memory only, bounded, and drops it when the task settles.** The truth of a finished reply is the task (`reply`, `reply_full`), as today; the streamed text is the live view of it, and the settled `text` event of N2 and the task replace it. No new file is written, so a rolled-back hostd has nothing to drop (the same reason the journal is its own file, `store/journal.rs`; Q83). A restart of hostd ends the run's text (the task resumes as a new turn, `runner::recover`); a client sees `phase` and the next message, never a stale tail.
4. **Revisioned sync is one counter per server and one revision per object, kept in memory under an epoch.** `rev` is a `u64` that grows by one for every change hostd announces (a task, a crewmate, a group, the pause switch, a held call). `epoch` is a random id made when hostd starts. A cursor is `"<epoch>.<rev>"`, opaque to clients. `crew_sync {since}` answers `unchanged`, `delta` (the objects that changed after `since`) or `snapshot` (read everything the way you do today, and start from this cursor). A restart of hostd, or a `since` older than what the ring still holds, is a `snapshot`: always correct, no new file, nothing to reconcile after a rollback (Q80).
5. **The number is taken where a client is told, not where a file is written.** Every change a client learns of passes `Hub::broadcast` (`server.rs:282`, where `moves_attention` already reads each crew line). Hooking the store instead would miss the changes that live in memory (`pending_approval`, `waiting_task`, a crewmate's status in `crewmate_list`) and would have to follow each of the 24 `broadcast_task` call sites and 10 direct `events::task` calls. What a client must re-read is exactly what hostd pushed.
6. **A client that does not ask gets the same bytes it always got.** Everything is behind two new capabilities, `crew_stream` and `crew_sync`, requested through the existing `push_wants` and listed in `info.caps` of a crew server. A connection that asked for neither gets the original line, byte for byte (the golden of E1's old-client check), and no new key on any push. A client built for R12 on a hostd that lacks the caps does today's polling.
7. **Backpressure is told, not guessed.** Today a connection over its 8 MiB queue silently misses broadcasts (`Hub::broadcast`: `let _ = tx.send(...)`) and the documented cure, "re-syncs on reconnect" (`protocol.rs:12-16`), does not happen because the connection stays open. R12 marks the connection and, once its queue has room, sends it `crew_resync {reason}` (forced past the cap, like `pty_dropped`). The Mac's relay does the same when its link to a crew server comes back. Text chunks are additionally sent only while the connection's queue is under half its cap, so a slow phone never loses a state event to make room for text.
8. **The pushes that carried whole tasks shrink for the clients that can read them back.** A connection that asked for `crew_sync` is pushed `crewmate_task` as `{ev, crewmate_id, rev, slim: true, task: {id, state, result?, error?, error_code?}}`, the fields a notification needs; the rest is one `crew_sync` away. Everyone else gets the whole task (Q82).

## Measured today

### What a client fetches, and when

| Client | Call | When | Code |
|---|---|---|---|
| Phone | `info`, then `push_wants {caps: [crew_run_events]}` | each connect | `connection_notifier.dart` `_checkProto` |
| Phone | `crewmate_list` (every crewmate, `last` is `{state, text, ts}`, `running_task` an id) | on open **and on every `crewmate_task`, `crewmate_updated`, `agent_approval`, `group_changed` push** (`ref.invalidateSelf()`, no debounce) | `crew_provider.dart` `isCrewListPush`, `CrewNotifier.build` |
| Phone | `crewmate_tasks {id, limit: 50}` (50 whole tasks: prompt, up to 50 steps, `reply`, `reply_full`, `review`) | when a chat opens, kept 5 minutes after it closes, **and on every `crewmate_task` push for that crewmate** | `crew_provider.dart` `crewmateTasksProvider`, `isTaskPushFor` |
| Phone | `crew_attention`, `crew_run_since` | on a push, on a gap | `crew_run.dart`, `inbox_providers.dart` |
| Desktop | `crewmate_list` per server | 200 ms after a `crewmate_task`, 100 ms after `crewmate_updated`, 200 ms after an approval | `stores/crew.svelte.ts` `onHostEvent`, `scheduleRefresh` |
| Desktop | `crewmate_tasks {limit: 100}` for the selected crewmate | **immediately on every `crewmate_task` of it** | `loadTasks` |
| Desktop | `crewmate_tasks {limit: 50}` per crewmate while the board is open | on every `crewmate_task` of that crewmate | `refreshCrewmateBoardTasks`, `loadBoardTasks` |

Nothing the client holds says "I am current as of X": every refetch is a whole list, and after a disconnect (a phone suspended for an hour, `_scheduleReconnect`, the Mac relay's `keep` loop, `crew/relay/mod.rs:352`) the only way to catch up is to read it all again.

### Why a step costs so much

`store_step` appends one 80-character step to `tasks.jsonl` and then calls `broadcast_task` (`runner/outcome.rs:55-64`): the push carries the **whole task**, every step so far (`MAX_STEPS = 50`). Sizes below are **modeled** from the field caps (a task with a 300-character prompt, 80-character steps with the tool name, `reply` 1.5 KiB, `reply_full` 6 KiB, a usage record), not captured from a server; the acceptance below makes the model a measurement (`bench`):

| Quantity | Modeled size |
|---|---|
| one `crewmate_task` push, a task at step 1 to 50 | 0.5 to 6.6 KiB, **3.5 KiB average** |
| the 50 pushes of one 50-step run, for every connected client | **175 KiB** |
| the slim form (decision 8) | 99 bytes (one push), 4.9 KiB for 50 |
| `crewmate_tasks {limit: 50}` of 50 finished 30-step tasks | **580 KiB** |
| `crewmate_list` of 10 crewmates | about 6 KiB [INFERENCE from `apps/mobile/test/fixtures/crewmate_list.json`: 4 crewmates, 2.5 KiB pretty-printed] |
| one phone with a chat open, one 50-step run | 50 pushes + 50 task-list refetches + 50 list refetches = **about 29 MiB** |
| the same on the desktop with that crewmate selected (`limit: 100`, 100 finished tasks) | **about 58 MiB** |

**Measured in the implementation** (`crew::tests::stream_sync`, one run of 50 tool calls through a real hostd, a crewmate with 60 finished tasks of 30 steps and a 6 KB full reply each, the JSON of every push and every reply a client receives, 53 pushes of the task): a phone as it is today (whole task per push, then `crewmate_tasks` with 50 and `crewmate_list`) **26,227,232 bytes**; a desktop (100 tasks) **32,050,872 bytes**; a client that asked for `crew_sync` (slim push, then `crew_sync` with the open crewmate watched) **210,575 bytes**, 124 and 152 times fewer. The model above (29 MiB) was within 15% of the phone's 25 MiB.

The refetch, not the push, is the cost, and it is made on a link where the phone's data passes the iroh relay and, through the Mac, an ssh tunnel (`crew/relay/mod.rs`, `connect` over `ssh -L`): two hops, each its own 8 MiB queue.

### What streams today

| Engine | Stream today | What the engine can emit live | Evidence |
|---|---|---|---|
| claude | `-p --output-format stream-json --verbose` (`engine/claude.rs:20-23`): one line per message, the whole `assistant` message at once; hostd reads the `tool_use`/`tool_result` and ignores the text until the `result` line | with `--include-partial-messages`: `stream_event` lines with `content_block_delta` and `text_delta` | **run on claude 2.1.332 (this note, a 150-line reply, haiku):** 54 lines, 32,978 bytes for a reply of 491 characters; 40 `text_delta`, **12.3 characters per delta, 285 to 300 bytes per line**: the envelope is 24 times the text. `delta.type` can also be `thinking_delta` and `input_json_delta` (the call's input, assembled): neither may ever leave hostd |
| omp | RPC: hostd waits for `prompt_result` and reads `agent_end`'s last assistant message (`engine/omp.rs:8-12, 195-231`) | `message_update` events (the strings are in the omp 15.x binary on this machine) | **recorded in the implementation:** `omp --mode rpc` for a 40-line reply emits `message_update` with `assistantMessageEvent.type` `text_start`, 24 `text_delta`s (`delta`, 6 to 12 characters) and `text_end`, between the assistant's `message_start` and `message_end` (`engine/testdata/omp-stream.jsonl`; the first two runs of the design phase were aborted by the provider, the third worked). A thinking model's `thinking_delta` has its own type and is not read |
| opencode | `run --format json`: `step_start`, `tool_use`, one `text` part, `step_finish` | the `text` part arrives whole | **run on opencode 2.0.16:** 5 lines; one `text` event with the whole 801-character answer. No deltas to stream, only an earlier arrival |
| codex | `exec --json`: `item.completed agent_message` once, the reply also in `--output-last-message` | no delta in the schema (`engine/testdata/codex-from-schema.jsonl`) | not run: the account on this machine is out of quota ("usage limit"), so this row is the recorded schema and docs only |
| terminal agents | a pty: the screen | `pty_output`, already live | no reply text exists as a message; unchanged |

hostd reads every line (`read_lines`, `engine/mod.rs:165-193`) and **keeps all of stdout in memory** to parse the `result` line at the end (`claude.rs:56-62` parses every line). With partial messages that is 67 times the reply (32,978 bytes of stdout for 491 characters): a 20,000-character reply is about 1.3 MB held and re-parsed per turn, unless the delta lines are dropped as they are read.

### How a slow client loses things

`Hub::broadcast` and `broadcast_cap` ignore the result of `Out::send` (`server.rs:282-305`); `Out::send` refuses at 8 MiB pending (`pty/out.rs:18`). A phone has **two** such queues in a row (`mobile/session.rs`: `push` into the filter task into `tx`), the Mac relay a third. A refused line is gone with no marker. N2's `seq` finds a loss when a later event arrives; it cannot find the **last** one (a `phase: done` that never arrived leaves a thread "running" for ever) and `crewmate_task` has no number at all.

### A defect in N2 found while reading (to be fixed here, test first)

`RunLog::emit` numbers an event and stores it only while `runs/<task>.events.jsonl` is under 512 KiB; past that it still pushes and still advances the in-memory `seq` (`run_events.rs:130-145`, `store/journal.rs:75-103`). After a restart of hostd the next number is read from the file's last line (`last_stored`), which is **lower** than what clients already hold; a client drops a line whose `seq` it has already applied, so every event after the restart of a task that filled its file is ignored. [read from code, not run] Fix: a run's `seq` generation (`gen`, the task's `restarts`) on the line, and the client resets when it changes (decision in the Wire section).

## Exists

- **Typed events with numbers and resume:** `crew::run_events` (`RunLog::emit`, `observe`, `since`), `events::run`, `PUSH_RUN_EVENTS`, `Hub::want`, `Hub::broadcast_cap`; commands `crew_run_since`, `push_wants`, `crew_attention` with phone scope `read` (`mobile/mod.rs:543-551`); the clients' appliers (`apps/desktop/src/lib/crew/runEvents.ts` `applyRun`, `applySince`; `apps/mobile/lib/core/protocol/crew_run.dart`, which already reads a type it does not know as `RunUnknown`).
- **One place every tool call passes:** `journal::feed` and the `ToolSink` of `TurnCtx` (`engine/mod.rs:296-313`, `runner/conversation.rs:262-313`); the same sink is what a text sink sits beside.
- **One place every client is told:** `Hub::broadcast`, with `moves_attention` as the precedent for reading a crew line by its text; `CrewEvent` with its exhaustive scope arm and cap arm (`crew/events.rs`), which makes a new event fail to compile until it has both.
- **The lines of an isolated crewmate's engine arrive as they are written:** `launch::output_isolated` passes each line to the same `read_lines` sink (`engine/launch.rs:411-446`), so one sink serves the helper path and the local one.
- **A bounded queue per connection and a marker for a cut client for terminals:** `pty::Out`, `pty_dropped` (`protocol.rs:12-16`); the model `crew_resync` copies.
- **Old-client rules:** additive wire under `PROTO = 2`; `kMinHostProto = 2` (`apps/mobile/lib/core/protocol/protocol_version.dart`); the golden `testdata/hostd/commands.json` and `protocol_golden.rs`; contract fixtures from the Rust serializer (`UPDATE_FIXTURES=1`).

## Missing

- A way for hostd to hear a reply while it is written (claude's partial messages, omp's `message_update`) and to say it to clients as it comes; hostd's engines read and discard text until the end.
- A cursor: nothing a client can hold that says what it has seen of the crew (tasks, crewmates, groups, the pause switch), and no call that returns only what changed after it.
- A revision on the objects a client lists, so that an applied copy is not overwritten by an older one that arrives late.
- A told loss: a slow connection or a reconnecting relay misses lines without a word, and the last line of a run cannot be found missing.
- A smaller push for a client that does not need the whole task in it.
- Seq regeneration after a restart of a task whose event file is full (the defect above).

## Why

The issue's two acceptance lines are the two halves: **a long reply streams on desktop and phone**, and **a phone that reconnects after an hour fetches a delta, not every task**. Beyond them, the numbers above are the real reason: on a phone with a chat open, one 50-step run moves about 29 MiB, nearly all of it task lists the phone already holds, over the slowest links in the product. A reply that arrives all at once at the end of a 10-minute turn, in a product whose pitch is working while the owner is away, reads as a hung agent; the thread should show it being written, as every chat client does.

## Dependencies

- **N2 (#696), merged.** The numbered events, `push_wants`, the clients' appliers. R12 adds to them and changes none of their wire.
- **No other roadmap item is required first.** R16 (#713) and R15 (#712) touch the same runner; the contact points are in "How the other roadmap items meet it".
- The claude CLI flag `--include-partial-messages` (present in 2.1.332, `claude --help`); omp's `message_update` (unverified, see above). Neither is a new dependency: they are flags of programs hostd already runs.

## Shape

### Streaming (`crew/stream/`)

- **Engines say text through a sink.** `TurnCtx` gets `text: Option<&TextSink>` next to `tools`, with `TextEvent::{Start {id}, Delta {id, text}, End {id}}`. `engine/claude.rs` adds `--include-partial-messages` (Q81; probed once per binary, `claude --help` lists it; a claude that lacks it streams nothing and works as today) and reads `stream_event`: `message_start` opens a message, a `content_block_delta` whose `delta.type` is `text_delta` is a delta, the next full `assistant` line closes it. `thinking_delta`, `input_json_delta`, `signature_delta`, every other delta type, and every event with a `parent_tool_use_id` (a sub-agent speaking, not the crewmate) are dropped without being read further. `omp.rs` maps `message_update` the same way once its real stream is recorded; `opencode.rs` and `codex.rs` emit one whole-message delta when the part or item completes (earlier than the `result`, not word by word). `message_id` is hostd's own (`<turn>.<n>`), the same for every engine.
- **The sink may discard the line.** `LineSink` returns whether the line stays in the buffer; `read_lines` removes a line the sink consumed, so partial-message lines never pile up in `stdout` and the final parse sees what it saw before.
- **hostd coalesces, scrubs, numbers and pushes.** `crew::stream::Streams` (on `CrewHub`, next to `runs`) holds, per running task, the text of the turn so far: at most **256 KiB**, whole messages dropped oldest first, a message cut at **128 KiB streamed** (it ends with `truncated: true`). A chunk is flushed when 1 KiB is pending or 150 ms have passed since the first pending character, and at the end of a message: about 7 pushes a second per task instead of 40, a quarter of the envelope bytes. **Scrubbing runs on the accumulated text with a hold-back**: a secret of the crewmate (`audit.scrubbed`, `audit/redact.rs`) can fall across two deltas, so the last characters that are a prefix of any secret are held until the next delta decides. A chunk never splits a Unicode scalar; `offset` counts Unicode scalar values (what `chars()` counts in Rust, `runes` in Dart, `[...s]` in JS), never UTF-8 bytes.
- **Pushed with the same rules as every capability:** `broadcast_cap(PUSH_STREAM, line)`, scope `read` in `crew_event_scope` (the settled reply is already at `read` in `text` and in `crewmate_task`), a cap arm in `crew_event_cap`. The phone's Mac relay forwards it to the phones that asked the same.
- **`crew_text_since {id, task, from?: {message_id, offset}}`** returns what is held from that point (`{messages: [{message_id, start, text, ended, truncated}], settled, more}`), at most 64 KiB a page. A settled task answers `{messages: [], settled: true}` and the client reads the task.
- **A client applies it as a document that grows:** `held[message_id]` is a string; a chunk at `offset == held.length` appends, below trims the overlap, above reads `crew_text_since`; at a `settled` `phase` or a `text` event the streamed text is replaced by the task's reply (idempotent), so a lost chunk never survives the end. While it streams the thread draws the tail as plain text and renders the markdown once it settles (re-rendering markdown for every chunk is the risk on a phone).

### Revisioned sync (`crew/sync.rs`)

- **`SyncLog` on the hub:** `epoch` (random at start), `rev` (`AtomicU64`), `by_key: HashMap<Key, u64>`, `by_rev: BTreeMap<u64, Key>` (an object's old entry is removed when it changes, so the ring is **distinct changed objects**, at most 8192; the oldest is evicted and `floor` is its `rev`). `Key` is `task:<crewmate>/<task>`, `crewmate:<id>`, `group:<id>`, or `crew` (pause, policy). A held or answered call is `crewmate:<id>` (it is part of `crewmate_list`'s row: `pending_approval`, `waiting_task`).
- **`Hub::broadcast` notes a crew line** (`sync::note(&line)`, reading `"ev":"crewmate_task"`, `crewmate_updated`, `group_changed`, `crew_paused`, `agent_approval`, `agent_approval_done`, `crewmate_approval_unanswered` by their text like `moves_attention`; other lines cost one `contains`), takes `rev`, and sends the connections that asked for `crew_sync` the line with `"rev": n` added (parsed once per crew push, tens a second at most), the others the original.
- **`crew_sync {since?, watch?, limit?}`**, cap `crew_sync`, phone scope `read`:
  - no `since`, another epoch, or `since < floor`: `{state: "snapshot", reason: "first" | "epoch" | "floor", cursor}`. The client reads `crewmate_list` and `crewmate_tasks` as today and keeps `cursor`.
  - nothing newer: `{state: "unchanged", cursor}` (about 60 bytes).
  - otherwise `{state: "delta", cursor, crewmates: [<row as crewmate_list makes it>], removed: [id], tasks: [{crewmate_id, rev, task}], groups: [id], crew: {paused}?, more}`. `crewmates` are the changed rows only; `tasks` carry the whole task for the changed tasks of the crewmates in `watch` (at most 8 crewmates; the chat the phone has open), everything else is told by its row. A page holds at most 100 tasks and **256 KiB**; `more: true` means ask again from the returned `cursor`, which is the `rev` of the last object in the page, so pages follow the order changes happened in.
  - **The cursor is read before the data** (in `crewmate_list`, `crewmate_tasks` and `crew_sync` alike), so a change that races a read is delivered twice, never lost; objects replace by id, and a copy whose `rev` is not newer than the held one is ignored.
- **No cursor on `crewmate_list` or `crewmate_tasks`** (their replies stay as they are). A client takes its first cursor with `crew_sync {}` (a `snapshot` of reason `first`) **before** it reads the lists, which is the same "cursor before data" order.
- **A push that names no task.** A task made or queued is pushed as `crewmate_task` with no `task` (`handlers/tasks.rs`, `triggers/gate.rs`, `telegram.rs`, `delegation/decide.rs`): a watched crewmate gets its newest 5 tasks whole in the delta (the new one is among them), an unwatched one is listed in `tasks_changed`.
- **Rev on pushes tells a client it missed one:** a connection that asked for `crew_sync` sees revs in order; a jump means a push was lost, and it calls `crew_sync` with its cursor. The tail case (the **last** push lost) is closed by `crew_resync` (sent with the next push, or by a watcher that checks the connection every second for a minute), by calling `crew_sync` when the app is foregrounded or a chat opens, and by one `crew_sync` after any reconnect: `unchanged` costs 60 bytes.

### Backpressure and resync

- `Hub::broadcast` and `broadcast_cap` check `Out::send`; a refusal sets `lost` on that connection (an entry beside `wants`). On the next line that fits, with `pending` under a quarter of the cap, hostd forces `{"ev": "crew_resync", "reason": "slow_client"}` first. Only connections that asked for `crew_sync` are told; an older client has nothing to read it with and keeps today's behaviour.
- `crew::relay::keep` sends `crew_resync {reason: "relay_reconnected", server}` to the phones that asked the Mac for `crew_sync`, when its link to a crew server is back (the events in the gap are gone). The Mac's own link to the crew server asks for `crew_run_events` and `crew_stream` only, **not** `crew_sync`: the crew server's slim and numbered `crewmate_task` would otherwise reach every relayed phone, old ones included, wrapped in `crew_event`. A phone behind a Mac gets the cursor through `crew_call` and the pushes as before.
- Text chunks use `Out::send` only while `pending` is under half the connection's cap (`Hub::broadcast_text`), else they are skipped for that connection and the next chunk's offset shows the hole.

### Wire

All additive under `PROTO = 2`. Capabilities `crew_stream` and `crew_sync` in `info.caps` of a crew server (`protocol.rs:111`), requested with `push_wants` (`Hub::want` learns the two names).

| Command / push | Phone scope | Shape |
|---|---|---|
| `crew_sync {since?, watch?, limit?}` | `read` | above; cap `crew_sync` |
| `crew_text_since {id, task, from?}` | `read` | above; cap `crew_stream` |
| push `crew_text {crewmate_id, task_id, message_id, offset, text, after_seq, end?, truncated?}` | `read` | `end: true` closes the message (`text` may be empty); only to connections that asked for `crew_stream` |
| push `crew_resync {reason, server?}` | `read` | `slow_client`, `relay_reconnected`; only to `crew_sync` connections |
| push `crewmate_task` for a `crew_sync` connection | `read` | `{ev, crewmate_id, rev, slim: true, task: {id, state, result?, error?, error_code?}}`; everyone else the whole task |
| `rev` on `crewmate_updated`, `group_changed`, `crew_paused`, `agent_approval*`, `crewmate_approval_unanswered` | as before | a `crew_sync` connection only |
| `gen` on `crew_run` and `crew_run_since` events | `read` | the task's `restarts` when the event was written; a client whose held `gen` is lower resets its `seq` and reads `crew_run_since` from 0 (the N2 defect) |

Each command gets its entry in `testdata/hostd/commands.json` and its arm in `required_scope`; each push its `CrewEvent` variant, scope arm and cap arm (the compiler enforces both). New configuration: none. No new file on disk, nothing in `crew.json` or `crewmate.json`.

## How the other roadmap items meet it

- **R10 (#707, AG-UI SSE).** One stream, two transports. `crew_run` and `crew_text` are what R10 projects; it never numbers or stores events of its own. Mapping: `phase running` to `RUN_STARTED`, `phase done|failed|cancelled` to `RUN_FINISHED` or `RUN_ERROR`; `tool_started`/`tool_ended` to `TOOL_CALL_START`/`END` (no `TOOL_CALL_ARGS`: a call's input never travels, N2); the first `crew_text` chunk of a `message_id` to `TEXT_MESSAGE_START`, each chunk to `TEXT_MESSAGE_CONTENT {delta}`, `end` to `TEXT_MESSAGE_END` (one-to-one, which is why chunks are a text channel and not numbered events); a settled `text` with no streamed message to the three events in one go. SSE `id:` is `seq` for a run event and `<after_seq>.<message_id>.<offset>` for a chunk, and `Last-Event-ID` is answered from `crew_run_since` and `crew_text_since`: AG-UI 1.0 has no stream resumption ([study-ag-ui.md](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/architecture/crew-autonomous-organizations/research/study-ag-ui.md) §2.9, ag-ui issue #2105), so a stock `HttpAgent` never sends it and an Atlas client may. R10 does not need `crew_sync`; a dashboard's `STATE_SNAPSHOT` is a snapshot read, and `STATE_DELTA` is out of scope. R10's note (not open yet) should cite this paragraph.
- **R9 (#706, AG-UI inbound engine).** An inbound AG-UI agent's `TEXT_MESSAGE_CONTENT` events feed the same `TextSink`; nothing else in hostd changes.
- **R15 (#712, durable approvals).** A task suspended on an approval is `phase: waiting`; its text stops with the turn (the held text is dropped at the turn's end, the next turn starts new messages), and a `crew_sync` `delta` tells a phone the card exists. `approval_held` stays what N2 made it.
- **R16 (#713, wrapper for codex and opencode).** Calls reach `classify` through hostd; text is a different path and not touched.
- **R14 (#711, audit chain).** The audit keeps `result_digest` of the settled reply as today; streamed chunks are not audited (they are a view of text the audit already digests) and never stored.
- **Notifications (N1).** Push and Telegram carry no streamed text; the privacy invariant is unchanged.

## DX and AX

- **Desktop and phone parity.** Same caps, same appliers: `apps/desktop/src/lib/crew/streamText.ts` and `apps/mobile/lib/core/protocol/crew_text.dart` (document-that-grows, with the same tests over the same fixtures), a `SyncCursor` in each client store. Both show the streaming message in the thread and a "catching up" row only while a `crew_sync` page runs.
- **CLI `--json` and MCP.** No `atlas` subcommand or MCP tool reads tasks today (`crates/atlas-cli` and `crates/atlas-tui` have no reference to `crewmate_tasks`), so R12 adds none. A script or an agent uses the wire (`crew_sync`, `crew_text_since`) over hostd's socket like every client. A long-running stream does not fit an MCP request and is not offered there.
- **Audit lines.** None for streaming. `crew_sync` and `crew_text_since` are reads (not audited, like `crew_run_since`).
- **i18n.** Strings a person reads: the "catching up" row, the note that a very long reply is shown in full once it ends (`truncated`), and the status of a reconnect. English and pt-BR in `i18n/messages/crew_chat/` through `bun run i18n:add`; machine output (`crew_sync`, `crew_text`) is never translated and no client parses a human string.
- **Rollback to an older hostd.** No new file or field: an older hostd ignores the two caps (it never lists them), a client that finds them absent in `info.caps` (read again on every connect) uses polling, and a newer hostd that was rolled back and upgraded again starts a new epoch, so every client takes one snapshot.
- **Older clients (alpha.28).** They ask only for `crew_run_events` and never call the new commands: their pushes are byte-identical (a golden over a recorded run), their `crewmate_list` and `crewmate_tasks` replies are unchanged, and a `crew_run` line gets a `gen` key only after the numbering started over (#984: they ignore it and stay as stuck as before). E1's check (item 8 of the acceptance: the previous alpha's desktop and mobile builds against the new server) is re-run against a server with R12 and a run that streams.
- **Linux, macOS, Windows.** hostd's `stream` and `sync` have no `cfg`: pure memory and the existing pushes. The crew server is Linux; claude's flag is the same on every platform; the isolated engine path (`output_isolated`, Unix) feeds the same sink; a Windows or macOS desktop is a client of the same wire. The Windows type-check has nothing platform-specific to check beyond a normal `clippy` of `atlas-host`.

## Alternatives

- **Put text deltas in `crew_run` with `seq`.** One counter for everything is attractive and is the first thing to try. Rejected: an alpha.28 client that did not ask for deltas would see a hole after every event (it must not be sent a number it cannot use), per-recipient numbering breaks `crew_run_since`'s "the events as they were pushed", and the events file would fill in minutes (decision 2). The `after_seq` on a chunk gives the one ordering that is needed.
- **Persist the revision log on disk.** Deltas would survive a restart of hostd. Rejected for the first version: restarts are rare (an upgrade), a snapshot after one is what clients do today, and a file shared with a rolled-back hostd needs the fingerprint dance `tasks.idx` has (`store/tasklog.rs`) to be trusted. Revisit if `hostd.log` shows restarts more than daily (Q80).
- **A `rev` field in `Task` (inside `tasks.jsonl`).** A rolled-back hostd re-serializes the task log on compaction and drops what it does not know (the reason the journal has its own file, `store/journal.rs:1-4`). Rejected.
- **Server-sent diffs of a task (JSON Patch per step).** Smaller than the whole task and larger than a slim push plus one `crew_sync`; it needs every client to apply patches to a document it may have lost. A snapshot and a slim push are simpler to get right on a phone.
- **A long poll or an ETag per list.** Cheap to add, but it is the polling this replaces: no per-object revisions, so one changed task still re-sends the page it is on.
- **Stream through a second connection (SSE or websocket) for text.** A second link per phone, its own reconnect and auth, over iroh. The existing multiplexed connection already carries pushes, and the one thing it lacked, a told loss, is `crew_resync`.
- **Raise the 8 MiB cap or never drop broadcasts.** Memory in the process that must not die (`pty/out.rs:1-7`); the cure for a slow reader is to tell it and let it read what it needs.

## Risks

- **Secrets across a chunk boundary.** A secret split between two deltas is not matched by a per-delta scrub. The hold-back rule is the control; its test is the one that matters most (a secret split at every possible position, and a hold-back that never grows past the longest secret). Streamed text is read-scoped like the settled reply, never thinking and never a call's input.
- **Partial messages change what claude prints.** `--include-partial-messages` adds `stream_event` lines (measured: 67 times the bytes). The `result` line, `session_id` and usage are unchanged in the run above; the recorded fixture and the existing claude parser tests must pass on a real stream with partials. A claude that rejects the flag is handled by the probe; a flag renamed later makes the stream silently absent, which the E2E below would catch.
- **omp's events are unverified.** If `message_update` is not forwarded in RPC mode, omp crewmates do not stream and the acceptance item is claude only; the note says so and the test records the truth first.
- **Phone rendering cost.** A markdown rebuild per chunk is a jank risk on a phone: tail as plain text while streaming, markdown at settle, one frame per 100 ms at most.
- **Slim `crewmate_task` is a second shape under one name** for a client that asked for it. It is opt-in and the body is a subset of the old one with a `slim: true` marker; a client that asks must handle it (the desktop's notification reads exactly the fields kept).
- **`Hub::broadcast` parses a line per crew push** to add `rev`. Tens a second at most (steps and phases); `agent_*` lines and everything not crew pay one `contains`. A bench in the acceptance keeps it honest.
- **The ring forgets.** More than 8192 distinct objects changed while a client was away makes a `snapshot`: correct, and no worse than today.
- **Two slow-client mechanisms** (`crew_resync` and `rev` jumps) overlap on purpose: a jump finds a loss in the middle, `crew_resync` the tail; neither alone finds both.

## Acceptance

Tests are written first and fail for the stated reason before the change. Fixtures come from the real Rust serializer (`UPDATE_FIXTURES=1`), the claude stream from a real recording.

1. **A long reply streams (issue line 1).** `crates/atlas-host/src/crew/engine/tests.rs`: a recorded `claude -p --include-partial-messages` stream (testdata, recorded on a real run, the 150-line one) yields chunks whose concatenation equals the `result` text, at most 1 KiB or 150 ms apart, and the same turn without a sink gives today's result. `crew/stream/tests.rs`: with a fake engine that prints deltas, a client that asked for `crew_stream` receives `crew_text` chunks and then the settled `text`; one that did not receives none; a delta of `thinking_delta`, `input_json_delta` or a sub-agent never appears on the wire.
2. **No secret, however it is split.** `crew/stream/tests.rs`: a crewmate secret split at every byte position across two and three deltas never reaches a pushed chunk, the held text, `crew_text_since` or the audit; the hold-back releases once the next delta shows it was not a secret.
3. **Resume.** `crew/stream/tests.rs` and `apps/mobile/test/core/protocol/crew_text_test.dart`, `apps/desktop/src/lib/crew/streamText.test.ts` (same fixtures): a dropped chunk, a duplicate and an out-of-order one end with the held text equal to the engine's; `crew_text_since` returns the rest; a settled task answers `settled: true` and the task's reply replaces the text.
4. **A phone back after an hour fetches a delta (issue line 2).** `crew/sync/tests.rs`: a client with a cursor, 30 tasks of 4 crewmates changed in between and 1 watched, gets `delta` with the changed rows and the watched crewmate's changed tasks only; the same cursor with nothing changed gets `unchanged`; a cursor from before a restart, one below `floor`, and none at all get `snapshot` with the stated reason. `bench` (`crates/atlas-host/benches` or a test with a printed size, run in the `Rust (Linux)` job): the bytes of that delta, of the 50 pushes of a 50-step run and of the refetches, **recorded as numbers in the PR** next to the model above, before and after.
5. **Nothing is lost between a read and the data.** `crew/sync/tests.rs`: a change made between the cursor read and the data read of `crew_sync` appears in the next call; applying the same page twice, or an older `rev` after a newer one, changes nothing.
6. **Backpressure is told.** `crates/atlas-host/src/server.rs` tests (next to `an_oversize_request_is_reported_and_the_connection_survives`): a connection that stops reading past its cap receives `crew_resync {slow_client}` once it drains, never before; its queue never passes the cap; a connection that did not ask for `crew_sync` receives nothing new. `crew/relay/tests.rs`: a relay whose crew-server link is cut and restored sends `crew_resync {relay_reconnected}` to the phones that asked.
7. **Old clients.** `mobile/tests.rs` and a golden: for a connection that asked only for `crew_run_events`, every push line over a recorded run (tool calls, an approval, a text, a restart) is byte-identical to `main`'s. `bun run mobile:check` and `bun run desktop:check` contract tests read the new `cursor` and `gen` keys without effect. E1's old-client item re-run: the previous alpha's desktop and phone list crewmates, open a thread and show tool rows against a hostd with R12.
8. **The N2 defect.** `crew/run_events.rs` tests: a task whose events file is full, a restart of hostd (a fresh `RunLog`), then more events: the clients' appliers accept them (`gen` raised) and `crew_run_since` is consistent.
9. **A new phone scope per command, and the golden.** `mobile/tests.rs` (`required_scope` of `crew_sync` and `crew_text_since` is `read`; `crew_event_scope` of `CrewText` and `CrewResync` is `read`); `protocol_golden.rs` with the two entries in `testdata/hostd/commands.json`.
10. **A crew server end to end.** `scripts/crew-e2e.sh` (the `Rust (Linux, root tests)` and crew e2e jobs): a crewmate with a stub engine that prints partial messages on an isolated server; a client on the socket receives the chunks in order, reconnects mid-reply, and ends with the same text and one `crew_sync` `delta`.
11. **Documentation and release.** `docs/crew.md` and `docs/pt-BR/crew.md` ("Run events and what needs you" gets the stream and the sync; "Protocol commands" the two commands), a `CHANGELOG.md` line under `## [Unreleased]`, `bun scripts/changelog-lint.ts`, `bun run i18n:check`.
