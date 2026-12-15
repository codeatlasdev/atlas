/** What a running crewmate's run events say about it right now, for `presenceOf` (pure, no store). */
import type { Crewmate } from "#lib/crew.ts";
import { currentRow, type RunState } from "#lib/crew/runEvents.ts";

/**
 * The step it is on (`<tool> <summary>`) and when its latest tool call began or ended, from its running task's run. A
 * call still running is activity by itself (a long build is not a silence): then there is no time to go stale from.
 */
export function liveOf(
	runs: Record<string, RunState | undefined>,
	crewmate: Pick<Crewmate, "running_task">,
): { step?: string; activityAt?: number } {
	const run = runs[crewmate.running_task?.id ?? ""];
	if (!run) return {};
	const row = currentRow(run);
	if (row) return { step: `${row.tool} ${row.summary ?? ""}`.trim() };
	const activityAt = run.rows.reduce((at, r) => Math.max(at, r.startedAt + (r.durationMs ?? 0)), 0);
	return activityAt > 0 ? { activityAt } : {};
}
