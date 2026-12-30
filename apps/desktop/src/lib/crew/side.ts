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

/** The engines hostd can ask with no tools (`runner::side`): only they answer beside their work. */
export const answersAtOnce = (engine: string) => engine === "claude" || engine === "omp";

/** Queued with nothing to say but that another task runs first: no step of a start, no reason it is held. */
export const plainQueue = (task: CrewmateTask) =>
	task.state === "queued" && !task.stage && !task.waiting_for && !task.preparing;

/** A queued task's place among what runs next, from 1; `0` for a message still being answered or none. */
export function placeInLine(task: CrewmateTask, tasks: readonly CrewmateTask[]): number {
	if (!plainQueue(task) || task.side?.state === "answering") return 0;
	const ahead = tasks.filter(
		(t) => t.state === "queued" && t.side?.state !== "answering" && (t.ts < task.ts || t.id === task.id),
	);
	return ahead.length;
}

/** The thread's order: what ran and runs as it was, then what waits, first to run first. */
export function threadOrder<T extends CrewmateTask>(tasks: readonly T[]): T[] {
	const waiting = tasks.filter((t) => t.state === "queued").sort((a, b) => a.ts - b.ts);
	return [...tasks.filter((t) => t.state !== "queued"), ...waiting];
}
