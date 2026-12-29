/**
 * Owns: what of a crewmate waits for the person, as the cards of the shared chat (`lib/chat/Dock`): its held calls and
 * its open questions, oldest first, with what only the crew knows about each. Pure.
 */
import { actOf } from "#lib/chat/act.ts";
import type { Waiting } from "#lib/chat/Dock.svelte";
import type { Turn } from "#lib/chat/model.ts";
import type { Crewmate, CrewmateTask, PendingApproval } from "#lib/crew.ts";
import { canGrantForTask, railText } from "#lib/crew/permissionMode.ts";
import { dateTime } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import { approvalHeadline } from "./approvalHeadline.ts";
import { ruleText } from "./ruleText.ts";
import { escapeUnseen, inputOmitted, splitReadOnly, splitUi } from "./taskView.ts";

/** The task a held call belongs to. */
export const taskOf = (crewmate: string, pa: PendingApproval) =>
	pa.pane_key.slice(`crew:${crewmate}:`.length);

/** Every held call of the crewmate, in the order of its tasks and of each run's events (hostd lists them in none). */
export function heldCalls(
	crewmate: Crewmate,
	tasks: readonly CrewmateTask[],
	runs: ReadonlyMap<string, Turn>,
): PendingApproval[] {
	const held = crewmate.pending_approvals ?? (crewmate.pending_approval ? [crewmate.pending_approval] : []);
	const at = (pa: PendingApproval): [number, number] => {
		const task = taskOf(crewmate.id, pa);
		const items = runs.get(task)?.items ?? [];
		return [
			tasks.findIndex((t) => t.id === task),
			items.findIndex((i) => i.kind === "approval" && i.id === pa.req),
		];
	};
	return held.length < 2
		? held
		: held.toSorted((a, b) => {
				const [x, y] = [at(a), at(b)];
				return x[0] - y[0] || x[1] - y[1];
			});
}

/** The arguments the shared card draws, for each way it names a call. */
const FILE_KEYS = [
	...["file_path", "path", "notebook_path", "filePath", "changes", "edits", "replace_all"],
	...["old_string", "old_text", "oldText", "new_string", "new_text", "newText", "content", "new_source"],
];

/** The arguments of a held call that its card does not draw, one `key: value` line each; nothing may pass unseen. */
export function otherArguments(tool: string, input: unknown): string {
	if (!input || typeof input !== "object") return "";
	const act = actOf({ tool, input });
	const given = input as Record<string, unknown>;
	const drawn =
		act.kind === "files"
			? FILE_KEYS
			: act.kind === "web"
				? ["url"]
				: act.kind === "plan"
					? ["plan"]
					: act.kind !== "other"
						? ["command"]
						: // One argument is the card's text, or the whole input is.
							[["command", "query", "pattern"].find((k) => typeof given[k] === "string" && given[k])];
	if (drawn[0] === undefined) return "";
	return Object.entries(given)
		.filter(([k]) => !drawn.includes(k))
		.map(
			([k, v]) =>
				`${escapeUnseen(k)}: ${escapeUnseen(typeof v === "string" ? v : (JSON.stringify(v) ?? String(v)))}`,
		)
		.join("\n");
}

export interface Known {
	/** Why this person may not answer a held call, or a question; `null` when they may. */
	noApprove: string | null;
	noAct: string | null;
	/** Request and ask ids already answered, here or elsewhere. */
	answered: (id: string) => boolean;
	failures: Readonly<Record<string, string | undefined>>;
	wholeInputs: Readonly<Record<string, { input?: unknown; failed?: boolean } | undefined>>;
}

function callCard(pa: PendingApproval, known: Known): Waiting {
	// An input hostd left out of the event is read whole first: nobody allows what they have not been shown.
	const omitted = inputOmitted(pa.tool_input_omitted);
	const whole = omitted ? known.wholeInputs[pa.req] : undefined;
	const notes: string[] = [];
	if (pa.reasked_after_restart) notes.push(m.crew_permission_reasked());
	if (pa.suspended)
		notes.push(m.crew_permission_suspended({ time: pa.expires_at ? dateTime(pa.expires_at * 1000) : "-" }));
	if (omitted) {
		notes.push(
			m.crew_chat_approval_input_large({ bytes: omitted.bytes, digest: omitted.sha256.slice(0, 12) }),
		);
		if (whole?.input === undefined)
			notes.push(whole?.failed ? m.crew_chat_approval_input_failed() : m.crew_chat_approval_input_loading());
	}
	if (pa.rail) notes.push(railText(pa.rail));
	if (pa.rule) {
		const words = ruleText(pa.rule);
		notes.push(m.crew_permission_held_by_rule({ rule: words.label }));
		if (words.reason) notes.push(words.reason);
	}
	const heading = omitted ? null : approvalHeadline(pa.tool_name ?? "", pa.tool_input);
	return {
		id: pa.req,
		kind: "approval",
		tool: pa.tool_name ?? "",
		input: omitted ? whole?.input : pa.tool_input,
		takes_reason: true,
		always: canGrantForTask(pa),
		always_label: m.crew_permission_allow_task(),
		waiting: omitted !== undefined && whole?.input === undefined,
		notes,
		...(heading ? { heading } : {}),
		...(known.noApprove === null ? {} : { locked: known.noApprove }),
		...(known.failures[pa.req] ? { error: known.failures[pa.req] } : {}),
	};
}

function questionCard(ask: NonNullable<CrewmateTask["ask"]>, known: Known): Waiting {
	return {
		id: ask.id,
		kind: "question",
		tool: "AskUserQuestion",
		questions: [
			{
				id: ask.id,
				question: ask.question,
				options: ask.options.map((o) => ({
					label: o.title,
					...(o.subtitle ? { description: o.subtitle } : {}),
				})),
			},
		],
		options_only: ask.allow_text === false,
		// `/ui` and `/readonly` open a task of their own.
		passes: (text) => splitUi(text).ui || splitReadOnly(text).readOnly,
		...(known.noAct === null ? {} : { locked: known.noAct }),
		...(known.failures[ask.id] ? { error: known.failures[ask.id] } : {}),
	};
}

/** The cards that wait, oldest first. */
export function waitingCards(
	crewmate: Crewmate,
	tasks: readonly CrewmateTask[],
	held: readonly PendingApproval[],
	known: Known,
): Waiting[] {
	const open = held.filter((pa) => !known.answered(pa.req));
	const out: Waiting[] = [];
	const placed = new Set<PendingApproval>();
	for (const t of tasks) {
		for (const pa of open)
			if (taskOf(crewmate.id, pa) === t.id) {
				placed.add(pa);
				out.push(callCard(pa, known));
			}
		if (t.state === "running" && t.ask && !t.ask.answered && !known.answered(t.ask.id))
			out.push(questionCard(t.ask, known));
	}
	// A call of a task the thread has not read yet still waits.
	for (const pa of open) if (!placed.has(pa)) out.push(callCard(pa, known));
	return out;
}
