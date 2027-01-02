/**
 * Owns: a crew task as a turn of the shared chat (`lib/chat`): what the task says (state, words, question, card) over
 * what its events say (`crew.runs`). Each fact has one owner: the task owns where it stands and what was answered, the
 * events own what was done. A server without run events still gets a thread, from the task's own steps. Pure.
 */
import { fromOf } from "#lib/chat/wire.ts";
import { isPicture } from "#lib/crew/attachments.ts";
import type { ApprovalItem, Item, MessageItem, ToolItem, Turn } from "#lib/chat/model.ts";
import type { TurnData } from "#lib/chat/rows.ts";
import type { Sent, TurnInput } from "#lib/chat/view.ts";
import type { Phase, PictureRef } from "#lib/chat/wire.ts";
import type { CrewmateTask, PendingApproval } from "#lib/crew.ts";
import { ACCOUNTS_AT_LIMIT, STOPPED, taskError } from "#lib/crew/budget.ts";
import { heldBy } from "#lib/crew/taskState.ts";
import { m } from "#lib/i18n/m.ts";
import { deviceName } from "./authors.ts";
import type { AnsweredApproval } from "./chat.svelte.ts";
import { failureOf } from "./taskOutcome.ts";

/** A message on its way, not a task yet. */
export interface Sending {
	id: string;
	prompt: string;
	state: "sending" | "failed";
	error?: string;
	pictures?: PictureRef[];
	files?: string[];
}

export interface CrewContext {
	/** The task's writer, when the chat has to name people. */
	author?: string | undefined;
	/** The call held for the person on this task (`crewmate.pending_approval`). */
	held?: PendingApproval | undefined;
	/** What was answered to a held call, here or by another person. */
	answered: (req: string) => AnsweredApproval | undefined;
	stopping: boolean;
	/** An answer sent from here that the task does not say yet. */
	sentAnswer?: { kind: "key" | "text"; value: string } | undefined;
	/** The whole reply of a summarized task was asked for. */
	full: boolean;
	/** The engine's name, said while nothing of it was heard. */
	engine?: string;
	/** The name of the server while it is being updated. */
	updating?: string | undefined;
	/** A queued task's place in line (`placeInLine`); absent for none. */
	place?: number | undefined;
	/** The task carries the engine's sign-in card, which says why it failed. */
	setup: boolean;
	/** The crew has rows of its own above the message (`TurnBefore`). */
	before: boolean;
}

const PHASE: Record<CrewmateTask["state"], Phase> = {
	queued: "queued",
	running: "running",
	done: "done",
	failed: "failed",
	cancelled: "cancelled",
	waiting_action: "waiting",
	unknown: "unknown",
};

/** A server without run events: the steps the task records are the calls; how one ended is not known. */
function fromSteps(task: CrewmateTask): ToolItem[] {
	const steps = task.steps ?? [];
	return steps.map((step, n) => {
		const space = step.text.indexOf(" ");
		const tool = space < 0 ? step.text : step.text.slice(0, space);
		const summary = space < 0 ? "" : step.text.slice(space + 1).trim();
		return {
			kind: "tool",
			id: `step${n}`,
			callId: `step${n}`,
			ord: n + 1,
			tool,
			...(summary ? { summary } : {}),
			status: task.state === "running" && n === steps.length - 1 ? "running" : "unknown",
			startedAt: step.ts,
			files: [],
		};
	});
}

/** Pictures the agent captured that no event carried (a task with a review shows them in its card). */
function captures(task: CrewmateTask, items: readonly Item[]): Item[] {
	if (task.review?.captures?.length) return [];
	const told = new Set(items.flatMap((i) => (i.kind === "picture" ? [i.picture.name] : [])));
	// The same bytes captured twice are one picture.
	const bytes = new Set<string>();
	return (task.attachments ?? [])
		.filter((a) => a.source === "agent" && !told.has(a.name) && !bytes.has(a.sha256) && bytes.add(a.sha256))
		.map((a, n) => ({
			kind: "picture",
			id: a.sha256,
			ord: Number.MAX_SAFE_INTEGER - 100 + n,
			at: task.finished_at ?? task.ts,
			picture: { hash: a.sha256, name: a.name, mime: a.mime, bytes: a.bytes_len, origin: "tool" },
		}));
}

/** The answer given before the message ran (`task.side`), as the crewmate's first words of the turn. */
function sideSaid(task: CrewmateTask): MessageItem | undefined {
	const side = task.side;
	if (!side?.answer || side.route === "now") return undefined;
	return {
		kind: "message",
		id: "side",
		ord: 0,
		at: 0,
		text: side.answer,
		last: false,
		truncated: false,
		settled: true,
	};
}

/** The turn as it is drawn: the events' turn with the task's word on state, held calls and captures. */
export function turnOf(task: CrewmateTask, events: Turn | undefined, ctx: CrewContext): Turn {
	const base: Turn = events ?? { id: task.id, seq: 0, gen: 0, held: [], items: [] };
	let items = base.items;
	// No events (an older server): the recorded steps stand in for them.
	if (!base.seq && !items.some((i) => i.kind === "tool")) {
		const steps = fromSteps(task);
		if (steps.length) items = [...steps, ...items];
	}
	// The task's reply replaces what was heard of it while it was being written.
	if (task.state === "done" && items.some((i) => i.kind === "message" && !i.settled))
		items = items.filter((i) => i.kind !== "message" || i.settled);

	const held = ctx.held;
	if (held && !items.some((i) => i.kind === "approval" && i.id === held.req)) {
		const item: ApprovalItem = {
			kind: "approval",
			id: held.req,
			ord: Number.MAX_SAFE_INTEGER - 200,
			tool: held.tool_name,
			expiresAt: held.expires_at && !held.suspended ? held.expires_at * 1000 : 0,
			heldAt: task.started_at ?? task.ts,
		};
		items = [...items, item];
	}
	// An answer given here, or by someone else, arrives before the run's own `approval_resolved`: nothing may wait for it.
	if (items.some((i) => i.kind === "approval" && !i.decision && ctx.answered(i.id)))
		items = items.map((i) => {
			const a = i.kind === "approval" && !i.decision ? ctx.answered(i.id) : undefined;
			return a
				? {
						...(i as ApprovalItem),
						decision: a.allow ? "allow" : "deny",
						source: "person",
						resolvedAt: a.at,
						...(a.comment ? { reason: a.comment } : {}),
					}
				: i;
		});
	// Only the answer of a call was seen: its line still says what it was about.
	if (items.some((i) => i.kind === "approval" && !i.tool))
		items = items.map((i) =>
			i.kind === "approval" && !i.tool ? { ...i, tool: m.crew_live_approval_a_call() } : i,
		);
	// A summarized task's words are the summary (or the whole reply when asked): the engine's final message, cut at what
	// an event carries, gives way to it.
	if (task.state === "done" && task.summarized) {
		const final = items.findLast((i) => i.kind === "message" && !i.parent);
		if (final) items = items.filter((i) => i !== final);
	}
	const extra = captures(task, items);
	if (extra.length) items = [...items, ...extra];
	// What the crewmate answered beside its work comes first; an answer that settled the message is the reply itself.
	const said = sideSaid(task);
	if (said) items = [said, ...items];

	// The events own what a running task waits on; the task owns every other state.
	// A message still being answered is in no queue yet: the receipt under it says where it stands.
	const unqueued = task.state === "queued" && task.side?.state === "answering";
	let phase: Phase | undefined = unqueued ? undefined : PHASE[task.state];
	let waitingOn = base.waitingOn;
	if (task.state === "running" && base.phase === "waiting") phase = "waiting";
	if (
		phase === "waiting" &&
		waitingOn === "call" &&
		!items.some((i) => i.kind === "approval" && !i.decision)
	) {
		phase = "running";
		waitingOn = undefined;
	}
	if (task.state === "waiting_action") waitingOn = "card";
	const { waitingOn: _w, ...rest } = base;
	return {
		...rest,
		items,
		phase,
		...(phase === "waiting" && waitingOn ? { waitingOn } : {}),
		...(base.startedAt === undefined && task.started_at ? { startedAt: task.started_at } : {}),
		...(base.endedAt === undefined && task.finished_at ? { endedAt: task.finished_at } : {}),
	};
}

/** What the person gave with the task: pictures to look at, and the names of the other files. */
function given(task: CrewmateTask) {
	const theirs = (task.attachments ?? []).filter((a) => a.source !== "agent");
	const files = theirs.filter((a) => !isPicture(a.mime)).map((a) => a.name);
	const images = theirs
		.filter((a) => isPicture(a.mime))
		.map((a) => ({
			hash: `${task.id}/${a.name}`,
			name: a.name,
			mime: a.mime,
			bytes: a.bytes_len,
			origin: "person",
		}));
	return { files, images };
}

export function inputOf(task: CrewmateTask, ctx: CrewContext): TurnInput {
	const { files, images } = given(task);
	const { stage, note } = heldBy(task);
	const updating =
		task.state === "queued" && ctx.updating
			? m.crew_chat_waits_for_update({ server: ctx.updating })
			: undefined;
	const error = updating ?? note;
	const from = fromOf(task.from);
	const sent: Sent = {
		text: task.prompt,
		at: task.ts,
		// Another agent's words are never put under the person's name.
		...(from ? { from } : ctx.author ? { author: ctx.author } : {}),
		...(images.length ? { images } : {}),
		...(files.length ? { files } : {}),
		...(task.state === "queued" ? { state: "queued" as const } : {}),
		...(error ? { error } : {}),
	};
	const input: TurnInput = {
		id: task.id,
		sent,
		phase: PHASE[task.state],
		stopping: ctx.stopping,
		...(ctx.engine ? { engine: ctx.engine } : {}),
		...(ctx.before ? { before: true } : {}),
		after: true,
	};
	// The live line is the one place that says a message waits, and why or how far down the queue.
	if (stage) input.stage = ctx.place ? { ...stage, place: ctx.place } : stage;
	if (stage && task.state === "queued") sent.quiet = true;
	if (task.state === "queued" && task.side?.state === "answering") {
		delete sent.state;
		delete input.stage;
		delete input.phase;
	}

	const reply = ctx.full && task.reply_full ? task.reply_full : (task.result ?? task.reply);
	if (task.state === "done") input.reply = reply ?? m.crew_chat_task_reply_done();
	if (task.reply_full) input.whole = task.reply_full;

	const ask = task.ask;
	const answered = ask?.answered ?? (ask ? ctx.sentAnswer : undefined);
	if (ask && (answered || task.state === "running")) {
		const by = ask.answered_by;
		input.ask = {
			question: ask.question,
			options: ask.options.map((o) => ({
				key: o.key,
				title: o.title,
				...(o.subtitle ? { detail: o.subtitle } : {}),
			})),
			...(answered
				? {
						answer: {
							text:
								answered.kind === "key"
									? (ask.options.find((o) => o.key === answered.value)?.title ?? answered.value)
									: answered.value,
							...(by && ctx.author ? { by: by.name } : {}),
						},
					}
				: {}),
		};
	}

	if (task.state === "failed" && !ctx.setup) input.error = failureOf(task);
	else if (
		task.state === "cancelled" &&
		(task.error_code === STOPPED || task.error_code === ACCOUNTS_AT_LIMIT)
	)
		input.error = { title: taskError(task) ?? "" };
	return input;
}

/** The line of an answered call: who, what it granted, from where. */
export function answeredText(a: AnsweredApproval | undefined): string | undefined {
	if (!a) return undefined;
	if (a.by) return a.device ? `${a.by} · ${deviceName(a.device)}` : a.by;
	return a.scope === "task" ? m.crew_chat_receipt_for_task() : undefined;
}

/**
 * The turns of a chat, oldest first, then the messages on their way. A turn whose task, events and context did not
 * change keeps its objects, so only the one that moved is derived again.
 */
export function createTurns() {
	const held = new WeakMap<CrewmateTask, { key: unknown[]; data: TurnData }>();
	return (
		tasks: readonly CrewmateTask[],
		runs: ReadonlyMap<string, Turn>,
		pending: readonly Sending[],
		contextOf: (task: CrewmateTask) => CrewContext,
		author?: string,
	): TurnData[] => {
		// A list that names a task twice must not draw two rows under one key.
		const seen = new Set<string>();
		const once = tasks.filter((t) => !seen.has(t.id) && seen.add(t.id));
		const out = once.map((task) => {
			const events = runs.get(task.id);
			const ctx = contextOf(task);
			const key = [
				events,
				ctx.author,
				ctx.held,
				ctx.stopping,
				ctx.sentAnswer,
				ctx.full,
				ctx.updating,
				ctx.engine,
				ctx.setup,
				ctx.before,
				ctx.place,
				...(events?.items.map((i) => (i.kind === "approval" ? ctx.answered(i.id) : undefined)) ?? []),
				ctx.held && ctx.answered(ctx.held.req),
			];
			const was = held.get(task);
			if (was && was.key.length === key.length && was.key.every((v, i) => v === key[i])) return was.data;
			const data = { input: inputOf(task, ctx), turn: turnOf(task, events, ctx) };
			held.set(task, { key, data });
			return data;
		});
		for (const p of pending)
			out.push({
				input: {
					id: p.id,
					sent: {
						text: p.prompt,
						state: p.state,
						...(author ? { author } : {}),
						...(p.error ? { error: p.error } : {}),
						...(p.pictures?.length ? { images: p.pictures } : {}),
						...(p.files?.length ? { files: p.files } : {}),
					},
				},
				turn: undefined,
			});
		return out;
	};
}
