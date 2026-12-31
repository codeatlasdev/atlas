/**
 * Owns: answering an entry of the attention list where it is shown (a Needs you row, a board card), without opening the
 * chat. Only answers that do not need the context the chat shows are offered here: allow or deny a held call, the plain
 * values of a card (retry, stop, skip, done...) and dismissing a failed task. Those that widen what the crewmate may do
 * without showing what they widen (allow a call the row does not show whole, override a refusal, raise a budget, add an
 * automation) and free answers stay in the chat, one click away. Pure of Svelte: `call` is the host command runner, so
 * tests give it a fake.
 */
import type { PendingApproval } from "#lib/crew.ts";
import type { AttentionEntry } from "#lib/crew/attention.ts";
import { withCommandId } from "#lib/crew/commandId.ts";
import { saidCall } from "#lib/crew/run/heldCall.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";

export type HostRun = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;

/** The values of a card answered in place, in the order of their buttons. */
const IN_PLACE = ["allow", "deny", "retry", "stop", "skip", "happened", "not_happened", "done", "dismiss"];

/** The pane key of a crewmate's task (hostd's `crew::pane::key`): what `agent_approve` names the held call by. */
export const taskPane = (crewmateId: string, taskId: string) => `crew:${crewmateId}:${taskId}`;

/**
 * The values `entry` can be answered with from the list, in button order. Empty: it is answered in the chat. `held`:
 * the call an `approval` waits for.
 */
export function inPlaceValues(entry: AttentionEntry, held?: PendingApproval): string[] {
	if (entry.kind === "failed") return ["dismiss"];
	// A question to an end user: it is theirs to answer, not this list's.
	if (entry.forEndUser) return [];
	const { via, values = [] } = entry.answer;
	if (via === "agent_approve") {
		const mine = saidCall(held).whole ? ["allow", "deny"] : ["deny"];
		return mine.filter((v) => values.includes(v));
	}
	if (via === "crew_task_unblock") return [...new Set(values)];
	if (via === "crewmate_action_answer") {
		return IN_PLACE.filter((v) => values.includes(v));
	}
	return [];
}

/** Whether `entry` has an answer the list cannot give: its row says "Review" and opens the chat. */
export function needsReview(entry: AttentionEntry, held?: PendingApproval): boolean {
	if (entry.kind === "failed" || entry.kind === "merge_ready" || entry.forEndUser) return false;
	if (entry.answer.via === "agent_approve") return !saidCall(held).whole;
	const values = entry.answer.values ?? [];
	return (
		values.some((v) => !IN_PLACE.includes(v)) ||
		entry.answer.input !== undefined ||
		inPlaceValues(entry).length === 0
	);
}

/** The words of a button. A value the agent chose (a `choose` card's option) is its own label. */
export function valueLabel(value: string): string {
	switch (value) {
		case "allow":
			return m.crew_chat_approval_prompt_allow();
		case "deny":
			return m.crew_chat_approval_prompt_deny();
		case "retry":
			return m.common_action_retry();
		case "stop":
			return m.crew_budget_card_stop();
		case "skip":
			return m.crew_chat_task_action_card_not_now();
		case "happened":
			return m.crew_chat_task_action_card_uncertain_happened();
		case "not_happened":
			return m.crew_chat_task_action_card_uncertain_not_happened();
		case "done":
			return m.common_action_done();
		case "dismiss":
			return m.crew_chat_task_action_card_dismiss();
		default:
			return value;
	}
}

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/** hostd refuses an Allow of a call whose input was left out of the event until the chat has shown it. */
export const INPUT_UNSEEN = "crew.approval.input_unseen";

/**
 * Answer `entry` with `value` (one of `inPlaceValues`). The answer of a held call is bound to `held`, the call the row
 * showed: hostd refuses it when the call changed. Rejects with hostd's error.
 */
export async function answerEntry(
	hostKey: string,
	entry: AttentionEntry,
	value: string,
	call: HostRun = hostCall,
	held?: PendingApproval,
): Promise<void> {
	const at = route(hostKey);
	if (entry.kind === "failed") {
		await call("crew_attention_dismiss", { ...at, id: entry.crewmateId, task: entry.taskId });
		return;
	}
	if (entry.answer.via === "crew_task_unblock") {
		await call("crew_task_unblock", {
			...at,
			id: entry.crewmateId,
			task: entry.taskId,
			skip: value === "skip",
		});
		return;
	}
	if (entry.answer.via === "agent_approve") {
		await withCommandId(`approve:${hostKey}:${entry.answer.req}`, (command_id) =>
			call("agent_approve", {
				...at,
				pane: taskPane(entry.crewmateId, entry.taskId),
				req: entry.answer.req,
				allow: value === "allow",
				scope: "once",
				...(held?.action_hash ? { action_hash: held.action_hash } : {}),
				command_id,
			}),
		);
		return;
	}
	await withCommandId(`action:${hostKey}:${entry.crewmateId}:${entry.taskId}`, (command_id) =>
		call("crewmate_action_answer", {
			...at,
			id: entry.crewmateId,
			task: entry.taskId,
			value,
			attachments: [],
			command_id,
		}),
	);
}

/** Cancel a queued or running task (`crewmate_cancel`). */
export function cancelTask(hostKey: string, crewmateId: string, taskId: string, call: HostRun = hostCall) {
	return withCommandId(`cancel:${hostKey}:${crewmateId}:${taskId}`, (command_id) =>
		call("crewmate_cancel", { ...route(hostKey), id: crewmateId, task: taskId, command_id }),
	);
}
