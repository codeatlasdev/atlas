/**
 * Owns: what the thread says when a task ends: the one human sentence for a failure (hostd's stable error codes worded
 * here, in the app's language), how much of the work finished before it, the usage of a finished task, and the terminal
 * view of a task that runs in one. No Svelte.
 */
import { errText } from "#lib/api.ts";
import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
import { taskError } from "#lib/crew/budget.ts";
import type { RunState } from "#lib/crew/runEvents.ts";
import { host } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { taskTerminal } from "#lib/crew/terminal/taskTerminal.svelte.ts";
import { toast } from "@codeatlasdev/ui";

/** hostd's names for a held call nobody answered, and for a session it could not find again after the answer. */
const APPROVAL_EXPIRED = "crew.approval.expired";
const SESSION_GONE = "crew.approval.session_gone";
/** hostd's name for a card of an automation's task that nobody answered in time. */
const CARD_EXPIRED = "crew.card.expired";

/** The most of an engine's own error text the thread shows; the rest is in the task. */
const RAW_ERROR_MAX = 400;

/**
 * hostd's codes of an engine that failed (`crew/engine/mod.rs::codes`), each with what the person can do about it. The
 * engine's own text (the provider's message, the model's name) follows the sentence: it is the detail that tells which.
 */
const ENGINE_FAILURES: Record<string, () => string> = {
	"crew.engine.needs_signin": m.crew_chat_engine_failed_needs_signin,
	"crew.engine.billing": m.crew_chat_engine_failed_billing,
	"crew.engine.usage_limit": m.crew_chat_engine_failed_usage_limit,
	"crew.engine.rate_limited": m.crew_chat_engine_failed_rate_limited,
	"crew.engine.model_unavailable": m.crew_chat_engine_failed_model_unavailable,
	"crew.engine.provider_error": m.crew_chat_engine_failed_provider_error,
	"crew.engine.not_started": m.crew_chat_engine_failed_not_started,
	"crew.engine.no_reply": m.crew_chat_engine_failed_no_reply,
	"crew.engine.session_lost": m.crew_chat_engine_failed_session_lost,
	"crew.engine.timeout": m.crew_chat_engine_failed_timeout,
	"crew.engine.helper_outdated": m.crew_chat_engine_failed_helper_outdated,
};

const clip = (text: string) => (text.length > RAW_ERROR_MAX ? `${text.slice(0, RAW_ERROR_MAX)}…` : text);

/** What a failed task says: a sentence for a code hostd names, else the error it recorded, else one plain word. */
export function failureSentence(t: Pick<CrewmateTask, "error" | "error_code" | "run">): string {
	if (t.error_code === APPROVAL_EXPIRED) return m.crew_live_failed_approval_expired();
	if (t.error_code === CARD_EXPIRED) return m.crew_live_failed_card_expired();
	if (t.error_code === SESSION_GONE) return m.crew_live_failed_session_gone();
	// The limit's own words are all there is to it: no detail follows.
	if (t.error_code === "crew.engine.timeout") return m.crew_chat_engine_failed_timeout();
	const engine = t.error_code ? ENGINE_FAILURES[t.error_code] : undefined;
	const text = taskError(t)?.trim();
	if (engine) return text ? `${engine()} ${m.crew_chat_engine_said({ text: clip(text) })}` : engine();
	if (!text) return m.crew_chat_task_message_failed();
	return clip(text);
}

/** How many steps ended well before the task stopped: the run's calls that finished, else the steps an older server records. */
export function finishedSteps(run: RunState | undefined, steps: readonly unknown[] | undefined): number {
	if (run && run.rows.length > 0) return run.rows.filter((r) => r.status === "ok").length;
	return steps?.length ?? 0;
}

/** How long a task worked (ms): what the engine reported, else from its start to its end. */
export function workedMs(t: Pick<CrewmateTask, "usage" | "started_at" | "finished_at">): number | undefined {
	if (t.usage?.duration_ms) return t.usage.duration_ms;
	return t.started_at && t.finished_at && t.finished_at > t.started_at
		? t.finished_at - t.started_at
		: undefined;
}

/**
 * Whether the task has a terminal to show: it runs in a pty of its own (a crewmate with an `engine` runs headless, with
 * no terminal at all) and the pty lives only while the task runs.
 */
export function taskHasTerminal(
	crewmate: Pick<Crewmate, "engine">,
	task: Pick<CrewmateTask, "state" | "pane">,
): boolean {
	return !crewmate.engine && task.state === "running" && !!task.pane;
}

/**
 * Show the terminal of a running task in the crewmate's own view (its history replayed, then live): the chat gives way
 * to it, the IDE workspace is never touched. The pty is found by the pane key hostd labelled it with; one that ended
 * meanwhile is said, never an empty pane. A failure is said, never swallowed.
 */
export async function openTaskTerminal(
	hostKey: string,
	crewmate: Pick<Crewmate, "id" | "name" | "engine">,
	task: Pick<CrewmateTask, "state" | "pane"> & { id?: string },
): Promise<void> {
	if (!task.pane || !taskHasTerminal(crewmate, task)) {
		toast.error(m.crew_chat_task_terminal_gone({ name: crewmate.name }));
		return;
	}
	try {
		const where = hostKey || "local";
		const found = (await host.ptyList()).find(
			(p) => p.scope?.pane_key === task.pane && (p.host ?? "local") === where && !p.exited,
		);
		if (!found) {
			toast.error(m.crew_chat_task_terminal_gone({ name: crewmate.name }));
			return;
		}
		taskTerminal.open = { hostKey, crewmateId: crewmate.id, taskId: task.id, pty: found };
	} catch (e) {
		toast.error(errText(e));
	}
}

/** The composer of the chat `from` sits in, to put the caret in it. */
export function composerOf(from: Element | null): HTMLTextAreaElement | null {
	const col = from?.closest(".chat-col") ?? document;
	return col.querySelector<HTMLTextAreaElement>("textarea[data-composer], textarea");
}
