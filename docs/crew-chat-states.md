---
title: "Crew chat states"
description: "Every state a crewmate's chat can be in, for contributors."
---

# Crew chat states

What a person can meet in a crew chat (atlas#1544): where each state comes from, what it says, what can be done, and the gallery scene that draws it. Words are message keys (`i18n/messages/`). Scenes are files in `apps/desktop/gallery/scenes`; **missing** means none draws it.

Paths: `crew/` and `chat/` are under `apps/desktop/src/lib/`; `hostd/` is `crates/atlas-host/src/crew/`. What holds a sent task is decided in one place, `heldBy` in `crew/taskState.ts`; the thread, header, sidebar and board read it.

## 1. Before

| State | Comes from | Words | Action | Scene |
|---|---|---|---|---|
| First meeting | `crew/chat/CrewChat.svelte` `firstTasks` | `crew/chat/FirstTasks.svelte` | pick a first task | missing |
| Empty chat | `chat/Chat.svelte` with no turns | starters | pick one, or type | `chat-next-empty` |
| Loading history | `CrewChat` `loading` | skeleton | none | missing |
| History failed | `crew.tasksError` | `crew_conv_load_failed` | Retry | missing |
| Crewmate archived | `routes/(app)/CrewmateView.svelte` `status` | `crew_status_archived_placeholder` | none: the box is read only | missing |
| Crew paused | `CrewmateView.svelte` `status` | `crew_status_paused_placeholder` | type; it waits | missing |
| Server offline | `CrewChat` `online` | `chat_offline`, `crew_chat_header_server_offline` | read only | `chat-next-offline` (thread only) |
| Older server, no run events | `crew/chat/turns.ts` `fromSteps` | the recorded steps | as usual | `chat-running` |

## 2. Sending

| State | Comes from | Words | Action | Scene |
|---|---|---|---|---|
| On its way | `crew/chat/chat.svelte.ts` `pending` `sending` | `chat_sent_sending` | none | missing |
| Not sent | `pending` `failed` | `chat_sent_failed` and the reason | Retry, Edit | `chat-next-failed` |
| Unconfirmed (the engine died) | `TurnInput.cut` | `chat_sent_unconfirmed` | send again | `chat-next-cut-unconfirmed` |
| Server updating | `crew/workspace/updating.svelte.ts` | `crew_chat_waits_for_update` | wait | missing |
| Pictures going up | `pending` `sending` with `images` | the pictures, `chat_sent_sending` | none | missing |

## 3. Before it starts

| State | Comes from | Words | Action | Scene |
|---|---|---|---|---|
| Queued | task `state: queued` | `chat_stage_queued`, time since it was sent | edit, remove | missing |
| Behind another task | `hostd/runner/cleanup.rs` `say_held` (`stage.after`); else the only running task (`behindOf`) | `crew_side_next_in_line`, `crew_side_place` (one line under the message) | show it, edit, remove | `chat-next-held` (row without the buttons) |
| Finishing the previous task | `StageCode::CleaningPrevious`, `cleanup.rs` `clean_up` | `chat_stage_cleaning_previous` | edit, remove | `chat-next-held` |
| Previous task's check | `StageCode::PreviousGate`, `clean_up` | `chat_stage_previous_gate` | edit, remove | missing |
| Previous task slow to close | `StageCode::CleanupStuck`, `stop_services` | `chat_stage_cleanup_stuck` | edit, remove | missing |
| Server full | `StageCode::ServerBusy`, `hostd/runner/slots.rs` `take` | `chat_stage_server_busy` | edit, remove | missing |
| Group full | `StageCode::GroupBusy`, `take` | `chat_stage_group_busy` | edit, remove | missing |
| Checking the engine | `StageCode::CheckingEngine`, `runner/mod.rs` `run_task` | `chat_starting` | Stop | `chat-next-first` |
| Getting the project | `StageCode::GettingProject`, `runner/prompt.rs`; `task.preparing` | `chat_stage_getting_project`, `crew_chat_task_message_downloading_preparing` | edit, remove | missing |
| Preparing the workspace | `StageCode::PreparingWorkspace`, `runner/conversation.rs`, `runner/pty.rs` | `chat_stage_preparing_workspace` | edit, remove | missing |
| A step of a newer hostd | `task.stage.code` not known | `chat_stage_other` | edit, remove | missing |
| Slow start | `crew/chat/ChatHeader.svelte`, `STILL_STARTING_MS` | `crew_nav_header_still_starting` | edit, remove; Stop once running | missing |
| Engine not connected | `crew.engine.needs_signin`, `not_installed` (`hostd/engine_login.rs`), said when the task is taken | `crew/chat/engineSetup.ts` card | sign in, install | `chat-next-finish-signed-out` (project chat card) |
| Account at its limit | `crew.engine.accounts_at_limit` (`hostd/runner/accounts.rs`) | `crew_accounts_task_stopped` | the accounts card | missing |
| Budget reached | `hostd/runner/budget.rs`, `action.kind: budget` | `crew/budget.ts` `budgetTitle` | raise, or stop | missing |

## 4. Working

| State | Comes from | Words | Action | Scene |
|---|---|---|---|---|
| Thinking | run event `reasoning` | `chat_thinking` | Stop | missing |
| Using a tool | `tool_started`, `tool_ended` (`hostd/run_events.rs`) | `chat/words.ts` `callText` | Stop | `chat-next-working` |
| Writing | `message` not settled | `chat_writing` | Stop | missing |
| Provider refused, retrying | `retrying` | `chat_retrying_in`, `chat_usage_limit` | Stop | `chat-next-retrying` |
| Long silence | `stalled` (`hostd/runner/watchdog.rs`) | `chat_silent`, `chat_silent_engine` | open terminal, Stop | `chat-next-silent` |
| Waiting for a crewmate or helper | `child`, `phase: waiting` `on: child` | `chat_waiting_for` | Stop | `chat-next-children` |
| Several tasks at once | each task is its own turn | its own live row | per turn | missing |
| A message sent meanwhile | a `queued` task, `chat/Composer.svelte` queue | `chat_sent_queued` | edit, remove | `chat-next-working` |
| Stopping | `ChatState.isStopping` | `chat_stopping` | none | missing |

## 5. Waiting for you

| State | Comes from | Words | Action | Scene |
|---|---|---|---|---|
| Approval | `approval_held`, `crewmate.pending_approval` | `chat_needs_approval` | allow, deny | `crew-decision-approval` |
| Question, choice | `task.ask`, `action.kind: input`, `choose` | `chat_needs_answer`, the question | answer | `crew-decision-question`, `chat-question` |
| Secret, sign-in, refused and other cards | `state: waiting_action`, `task.action` | `crew/chat/TaskActionCard.svelte` | what the card offers | missing |
| Expired | `crew.approval.expired`, `crew.card.expired` | `crew_live_failed_approval_expired`, `crew_live_failed_card_expired` | edit and resend | missing |
| Answered elsewhere or by someone else | `approval_resolved`, `crew.settledBy` | the receipt line | none | `crew-decision-elsewhere` |
| This computer may not answer | the device's scopes | `crew.scopeReason` | answer elsewhere | `crew-decision-locked` |

## 6. After

| State | Comes from | Words | Action | Scene |
|---|---|---|---|---|
| Done | `state: done` | the reply | copy, follow up | `chat-done`, `chat-next-done` |
| Done with nothing to say | `done` with no reply | `crew_chat_task_reply_done` | follow up | `chat-next-finish-nothing` |
| Partial answer | `TurnInput.cut` | the text so far | send again | `chat-next-cut` |
| Files, captures, pull request | `task.review`, `tool_ended.files`, `picture` | `crew/chat/TaskReview.svelte` | open | `chat-next-finish-checks`, `chat-next-pictures-done` |
| Failed | `state: failed`, `error_code` | `crew/chat/taskOutcome.ts` `failureOf`; the engine's text under Details | retry, edit and resend | `chat-next-failed` |
| Timed out | `crew.engine.timeout`, `crew.budget.wall_time` | `crew_chat_engine_failed_timeout`, `crew_budget_task_wall_time` | retry | missing |
| Stopped | `state: cancelled` | turn header | retry | `chat-next-stopped` |
| Connection lost and back | the server's `online` | `chat_offline` | none | `chat-next-offline` |
| Long answer, long history | the turns | as above | find, scroll | `chat-next-answer`, `chat-next-long` |

## 7. Who

| State | Comes from | Words | Action | Scene |
|---|---|---|---|---|
| Only me | one person on the server | no author line | | `chat-done` |
| Shared chat | `crew/chat/authors.ts` `isShared` | author lines | | missing |
| A person outside the crew | `author.kind: end_user` | "name (via app)" | | missing |
| An automation, Telegram, the phone | `task.source` (`crew/chat/taskView.ts` `sourceLabel`) | `crew_chat_task_source_*` | | missing |
| Another crewmate | `crew/delegation.ts` `delegatedByLine` | who asked | open | missing |

## 8. How

The gallery derives these from every scene (`apps/desktop/gallery/states.ts`), so they have no scene of their own.

| Way of using | Where it is handled |
|---|---|
| Keyboard | native buttons; `chat/Composer.svelte` keys |
| Screen reader | `chat/Thread.svelte` polite region, `chat/Transcript.svelte` `role="log"` |
| Reduced motion | `prefers-reduced-motion` in `chat/MessageText.svelte`, `chat/Stage.svelte` |
| 1000 px and narrow, light, imported theme | theme tokens; gallery states |
| pt-BR | the message catalog; `crew/taskState.test.ts` walks states and reasons in both languages |
| A word of 45 letters | `chat-next-long-words` |
