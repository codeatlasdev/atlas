/**
 * Owns: what a task says about a message answered beside the crewmate's work (`task.side`, hostd's `runner::side`): its
 * shape and the words of its receipt and mark. Pure.
 */
import type { CrewmateTask } from "#lib/crew.ts";
import { elapsed } from "#lib/crew/board/boardText.ts";
import { m } from "#lib/i18n/m.ts";

export interface TaskSide {
	state: "answering" | "answered" | "unanswered";
	/** `now`: the answer settled the message; `after`: it is a task, in the queue or run. */
	route: "now" | "after";
	/** Why the message could not start at once. */
	why: "working" | "card" | "queue" | "server_busy" | "group_busy" | "paused";
	/** The request the crewmate was on, cut short, and since when (seconds). */
	doing?: string;
	doing_since?: number;
	step?: number;
	of?: number;
	answer?: string;
	reason?: "no_engine" | "paused" | "budget" | "failed";
}

/** What the crewmate was on when the message arrived: "On: fix the coupon · step 4 of 5 · 12m". Empty when nothing. */
export function doingLine(side: TaskSide, now: number): string {
	if (!side.doing) return "";
	const parts: string[] = [m.crew_side_on_now({ task: side.doing })];
	if (side.step && side.of) parts.push(m.crew_side_step({ step: side.step, of: side.of }));
	if (side.doing_since) parts.push(elapsed(side.doing_since * 1000, now));
	return parts.filter(Boolean).join(" · ");
}

/** The mark of an answer given while the crewmate could not start the message, and why it could not. */
export function answeredMark(side: TaskSide): string {
	switch (side.why) {
		case "working":
			return m.crew_side_answered_working();
		case "card":
			return m.crew_side_answered_card();
		case "server_busy":
		case "group_busy":
			return m.crew_side_answered_busy();
		default:
			return m.crew_side_answered_queued();
	}
}

/** Why there is no answer, and what happens to the message. */
export function unansweredLine(side: TaskSide, name: string): string {
	switch (side.reason) {
		case "paused":
			return m.crew_side_paused({ name });
		case "budget":
			return m.crew_side_budget();
		case "no_engine":
			return m.crew_side_no_engine();
		default:
			return m.crew_side_failed();
	}
}

/**
 * What the note under a task's turn says: the receipt while the message waits, the mark once it is answered. `null` when
 * there is nothing left to say (an answer that never came, on a task that has since run).
 */
export function sideNote(task: CrewmateTask) {
	const side = task.side;
	if (!side) return null;
	const waiting = task.state === "queued";
	if (side.state === "answered") {
		return { side, receipt: false, mark: answeredMark(side) };
	}
	return waiting ? { side, receipt: true, mark: "" } : null;
}
