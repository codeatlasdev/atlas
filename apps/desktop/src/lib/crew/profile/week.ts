/**
 * Owns: what a crewmate's profile says about its recent work, from the tasks the store holds (newest first, times in
 * milliseconds): the last few with a result chip, and the week's tasks done and time worked. Pure.
 */
import type { CrewmateTask, TaskState } from "#lib/crew.ts";

export const WEEK_MS = 7 * 24 * 60 * 60 * 1000;
export const RECENT_TASKS = 5;

/** The chip of a task's result: the states a person tells apart; a task still on its way reads as its own. */
export type ResultChip = "done" | "failed" | "cancelled" | "running" | "queued" | "waiting";

export function chipOf(state: TaskState): ResultChip | null {
	switch (state) {
		case "done":
		case "failed":
		case "cancelled":
		case "running":
		case "queued":
			return state;
		case "waiting_action":
			return "waiting";
		default:
			return null;
	}
}

/** The first line of what was asked, cut for a row. */
export function promptLine(prompt: string, max = 90): string {
	const line = prompt.trim().split("\n", 1)[0]!.trim();
	return [...line].length > max ? `${[...line].slice(0, max - 1).join("")}…` : line;
}

export function recentTasks(tasks: CrewmateTask[], n = RECENT_TASKS): CrewmateTask[] {
	return [...tasks].sort((a, b) => b.ts - a.ts).slice(0, n);
}

export interface WeekStats {
	done: number;
	workedMs: number;
}

/** Tasks finished successfully in the 7 days before `now`, and the time they ran (those with a start and an end). */
export function weekStats(tasks: CrewmateTask[], now: number): WeekStats {
	let done = 0;
	let workedMs = 0;
	for (const t of tasks) {
		const end = t.finished_at ?? t.ts;
		if (now - end > WEEK_MS) continue;
		if (t.finished_at && t.started_at && t.finished_at >= t.started_at)
			workedMs += t.finished_at - t.started_at;
		if (t.state === "done") done++;
	}
	return { done, workedMs };
}
