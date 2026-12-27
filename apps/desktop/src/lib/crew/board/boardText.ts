/** Board card text (pure): elapsed time, finish time and the "needs you" line of a card. */
import type { BoardCard } from "#lib/crew/board.ts";
import { budgetTitle } from "#lib/crew/budget.ts";
import { fmtElapsed } from "#lib/crew/chat/taskView.ts";
import { dateTime } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";

/** hostd's `waiting_for` while every agent slot of the crew server is taken (`BUSY`, runner/slots.rs). */
const SERVER_BUSY = "server busy";

/** Elapsed ms → "1m 23s" up to an hour, then "3h 5m" / "1d 2h" (`fmtElapsed`). */
export function elapsed(startedAt: number | undefined, n: number): string {
	const ms = n - (startedAt ?? n);
	if (ms < 0) return "";
	const s = Math.floor(ms / 1000);
	if (s < 60) return `${s}s`;
	if (s >= 3600) return fmtElapsed(ms);
	const min = Math.floor(s / 60);
	const rem = s % 60;
	return rem === 0 ? `${min}m` : `${min}m ${rem}s`;
}

/** hostd's `Stage::code` in words. `server_busy` also arrives as `waiting_for`, which every hostd sends. */
const STAGES: Record<string, () => string> = {
	cleaning_previous: () => m.crew_workspace_queue_cleaning_previous(),
	cleanup_stuck: () => m.crew_workspace_queue_cleanup_stuck(),
	previous_gate: () => m.crew_workspace_queue_previous_gate(),
	checking_engine: () => m.crew_workspace_queue_checking_engine(),
	getting_project: () => m.crew_workspace_queue_getting_project(),
	preparing_workspace: () => m.crew_workspace_queue_preparing_workspace(),
	server_busy: () => m.crew_workspace_board_queued_server_busy(),
	group_busy: () => m.crew_workspace_queue_group_busy(),
};

/** How long a step lasts before its line also says for how long. */
const STAGE_TICKS_MS = 10_000;

/**
 * The line of a queued task: why it is not starting, nothing for a plain queue (the column already says Queued). `stage` says
 * what hostd waits on, with the time once that is long (`now` given); `waiting_for` is hostd's own word for the reason
 * (`BUSY` in crates/atlas-host/src/crew/runner/slots.rs); a reason this build does not know shows as sent.
 */
export function queuedLabel(
	task: { waiting_for?: string; stage?: { code: string; since: number } },
	now?: number,
): string {
	const stage = task.stage && STAGES[task.stage.code];
	if (task.stage && stage) {
		const ms = now === undefined ? 0 : now - task.stage.since * 1000;
		return ms >= STAGE_TICKS_MS ? `${stage()} · ${elapsed(task.stage.since * 1000, now!)}` : stage();
	}
	if (!task.waiting_for) return "";
	if (task.waiting_for === SERVER_BUSY) return m.crew_workspace_board_queued_server_busy();
	return m.crew_workspace_board_queued_reason({ reason: task.waiting_for });
}

/** A finish timestamp: the time alone when it is today, else with the day ("Tue 14:32", "Oct 20, 14:32"). */
export function finishedLabel(ts: number | undefined, now: number = Date.now()): string {
	if (!ts) return "";
	const time = { hour: "2-digit", minute: "2-digit" } as const;
	const d = new Date(ts);
	const n = new Date(now);
	if (d.toDateString() === n.toDateString()) return dateTime(ts, time);
	const week = 6 * 24 * 3600_000;
	return dateTime(
		ts,
		now - ts < week ? { weekday: "short", ...time } : { month: "short", day: "numeric", ...time },
	);
}

/** Action kind → human readable short label. */
export function actionLabel(card: BoardCard): string {
	const a = card.task.action;
	if (!a && card.task.state === "unknown") return m.crew_unknown_update();
	if (!a)
		return card.crewmate.pending_approval
			? m.crew_workspace_board_wants_approval()
			: m.crew_workspace_board_needs_input();
	switch (a.kind) {
		case "input":
			return a.label;
		case "choose":
			return a.question;
		case "connect_github":
			return m.crew_workspace_board_connect_github();
		case "provide_secret":
			return a.label;
		case "sign_in_engine":
			return m.crew_chat_task_action_card_sign_in_to_engine({ engine: a.engine });
		case "add_trigger":
			return m.crew_workspace_board_add_trigger();
		case "refused":
			return m.crew_workspace_board_work_refused();
		case "unattended_engine":
			return m.crew_chat_task_action_card_unattended_title({ engine: a.engine });
		case "engine_limit":
			return m.crew_accounts_card_title({ crewmateName: card.crewmate.name });
		case "budget":
			return budgetTitle(a.limit, card.crewmate.name);
		case "delegation":
			return m.crew_workspace_board_delegation_needs_ok({ from: a.from_name });
		case "approval":
			return m.crew_workspace_board_approval_needs_ok({ tool: a.tool });
		case "unknown":
			return m.crew_unknown_update();
		default:
			return m.crew_workspace_board_needs_input();
	}
}
