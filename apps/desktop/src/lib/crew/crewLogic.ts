import type { CrewmateTask, TaskState } from "#lib/crew.ts";

/**
 * Derive a short display tag from the crewmate's role field.
 */
export function roleTag(role: string): string {
	if (!role) return "";
	const colonIdx = role.indexOf(":");
	if (colonIdx !== -1) {
		const before = role.slice(0, colonIdx).trim();
		if (before.length > 0 && before.length <= 20) return before;
	}
	const firstWord = role.split(/\s+/)[0];
	if (firstWord && firstWord.length <= 15 && /^[A-Z]/.test(firstWord) && /[A-Z]/.test(firstWord.slice(1)))
		return firstWord;
	return "";
}

/**
 * Return icon prefix for list row preview.
 */
export function previewIcon(last?: { state: TaskState; ts: number }, state?: string): string {
	if (state === "needs_you") return "needs_you";
	if (last?.state === "done") return "done";
	if (last?.state === "failed") return "failed";
	return "";
}

/**
 * Group tasks for Discord cozy mode.
 * Input tasks must be ordered oldest-first.
 * Returns same-length array with groupStart flag per task.
 */
export function groupTasks(tasks: CrewmateTask[]): Array<{ task: CrewmateTask; groupStart: boolean }> {
	const GROUP_GAP_MS = 7 * 60 * 1000;
	return tasks.map((task, i) => {
		if (i === 0) return { task, groupStart: true };
		const gap = task.ts - tasks[i - 1].ts;
		return { task, groupStart: gap > GROUP_GAP_MS };
	});
}

/** What was unread when a chat was opened: newer than `seen` (the last one read before) and up to `upTo` (the newest then). */
export interface UnreadMark {
	seen: number;
	upTo: number;
}

/**
 * Where the "New" divider goes in a chat (tasks oldest first, `ts` in ms like the mark): above the first task that was
 * unread when the chat was opened. A task that arrives while it is open, one you send included, is read as it comes and
 * never moves the divider. -1 when nothing was unread, or the crewmate was never opened before (`seen` 0).
 */
export function unreadDividerIndex(tasks: CrewmateTask[], mark: UnreadMark | null): number {
	if (!mark || mark.seen === 0) return -1;
	// A reply that arrived while the chat was closed counts by when it arrived, not by when its task began.
	return tasks.findIndex((t) => {
		const at = t.finished_at ?? t.ts;
		return at > mark.seen && at <= mark.upTo;
	});
}

/**
 * True when the newest task (tasks is newest first) is a running ask that accepts free text — the composer
 * should hint the owner to type their answer. Only the LIVE mechanism (`task.ask`) qualifies; a plain typed
 * message IS the answer, so the placeholder is useful only when `allow_text !== false`.
 */
export function hasRunningLiveAsk(tasks: CrewmateTask[]): boolean {
	const t = tasks[0];
	return !!t && t.state === "running" && !!t.ask && !t.ask.answered && t.ask.allow_text !== false;
}
