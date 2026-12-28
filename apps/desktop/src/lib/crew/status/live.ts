/** What a running crewmate's run events say about it right now, for `presenceOf` (pure, no store). */
import type { Crewmate } from "#lib/crew.ts";
import type { Turn } from "#lib/chat/model.ts";
import { currentCall, lastCallAt } from "#lib/crew/run/turn.ts";

/**
 * The step it is on (`<tool> <summary>`) and when its latest tool call began or ended, from its running task's run. A
 * call still running is activity by itself (a long build is not a silence): then there is no time to go stale from.
 */
export function liveOf(
	runs: ReadonlyMap<string, Turn>,
	crewmate: Pick<Crewmate, "running_task">,
): { step?: string; activityAt?: number } {
	const turn = runs.get(crewmate.running_task?.id ?? "");
	const row = currentCall(turn);
	if (row) return { step: `${row.tool} ${row.summary ?? ""}`.trim() };
	const activityAt = lastCallAt(turn);
	return activityAt ? { activityAt } : {};
}
