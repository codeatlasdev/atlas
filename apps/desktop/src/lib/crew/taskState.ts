/**
 * Owns: what holds a task that was sent and not answered. The thread, the header, the sidebar and the board all read it
 * from here, so they never disagree. Pure.
 */
import { isStage, stageWords } from "#lib/chat/stageWords.ts";
import type { Stage } from "#lib/chat/view.ts";
import type { CrewmateTask } from "#lib/crew.ts";
import { elapsed } from "#lib/crew/board/boardText.ts";
import { m } from "#lib/i18n/m.ts";

/** hostd's `waiting_for` words (`BUSY`, `GROUP_BUSY` in runner/slots.rs), as step codes. */
const WAITING_FOR: Record<string, string> = { "server busy": "server_busy", "group busy": "group_busy" };

/** How long a step lasts before a one-line surface also says for how long. */
const STAGE_TICKS_MS = 10_000;

/** The step a task is on and since when, and what more there is to say of it. Nothing once it runs or ended. */
export function heldBy(task: CrewmateTask): { stage?: Stage; note?: string } {
	if (task.state !== "queued" && task.state !== "running") return {};
	const waiting = task.waiting_for ? WAITING_FOR[task.waiting_for] : undefined;
	let note: string | undefined;
	if (task.state === "queued") {
		if (task.preparing) note = m.crew_chat_task_message_downloading_preparing({ preparing: task.preparing });
		// A reason this build does not know is shown as hostd sent it.
		else if (task.waiting_for && !waiting)
			note = m.crew_workspace_board_queued_reason({ reason: task.waiting_for });
	}
	let stage: Stage | undefined;
	// A step this build has no words for gives way to a reason it does know.
	if (task.stage && (isStage(task.stage.code) || !waiting))
		stage = {
			code: task.stage.code,
			since: task.stage.since * 1000,
			...(task.stage.after ? { after: task.stage.after } : {}),
		};
	// An older hostd, or a plain queue: the wait began when the message was sent.
	else if (task.state === "queued")
		stage = { code: task.preparing ? "getting_project" : (waiting ?? "queued"), since: task.ts };
	return { ...(stage ? { stage } : {}), ...(note ? { note } : {}) };
}

/**
 * One line for a queued task where there is no thread around it (header, sidebar, board); nothing for a plain queue,
 * which those already say.
 */
export function heldLine(task: CrewmateTask, now?: number): string {
	const { stage, note } = heldBy(task);
	if (!stage || stage.code === "queued") return note ?? "";
	const line = note && !isStage(stage.code) ? note : stageWords(stage.code);
	const ms = now === undefined || stage.since === undefined ? 0 : now - stage.since;
	return ms >= STAGE_TICKS_MS ? `${line} · ${elapsed(stage.since, now!)}` : line;
}

/** The task a queued one waits behind: the one hostd names, else the only one running while nothing else holds it. */
export function behindOf(task: CrewmateTask, tasks: readonly CrewmateTask[]): CrewmateTask | undefined {
	if (task.state !== "queued") return undefined;
	const after = task.stage?.after;
	if (after) return tasks.find((t) => t.id === after);
	if (task.stage || task.waiting_for || task.preparing) return undefined;
	const running = tasks.filter((t) => t.state === "running");
	return running.length === 1 ? running[0] : undefined;
}
