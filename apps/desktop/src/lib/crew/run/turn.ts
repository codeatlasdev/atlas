/**
 * Owns: what the crew reads of a task's turn (the shared fold of `crew_run` and `crew_text`, `lib/chat/model.ts`)
 * outside the thread: the call it is on, the calls held for a person, and the capability that pushes the events. Pure.
 */
import type { ToolItem, Turn } from "#lib/chat/model.ts";

/** The capability a crew server reports in `info.caps` when it pushes run events and lists what needs a person. */
export const RUN_EVENTS_CAP = "crew_run_events";

export function hasRunEvents(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(RUN_EVENTS_CAP);
}

/** The call the crewmate is in the middle of: the newest still running. */
export function currentCall(turn: Turn | undefined): ToolItem | undefined {
	return turn?.items.findLast((i): i is ToolItem => i.kind === "tool" && i.status === "running");
}

/** When the latest tool call began or ended. */
export function lastCallAt(turn: Turn | undefined): number | undefined {
	let at = 0;
	for (const i of turn?.items ?? []) if (i.kind === "tool") at = Math.max(at, i.startedAt + (i.ms ?? 0));
	return at || undefined;
}
