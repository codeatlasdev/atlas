/**
 * Owns: the fold of a conversation's numbered events and live text into turns and items, the same for a crew chat and a
 * project chat (atlas#1544). Pure and immutable: what did not change keeps its identity, so the view redraws only the
 * turn that moved. Delivery is unreliable by design (a dropped connection, a replay, a hostd newer than the app):
 * every order of the same lines ends in the same turns.
 */
import { applyChunk as growText, withoutAction, type TaskText } from "#lib/crew/streamText.ts";
import type {
	Chunk,
	Event,
	FileDelta,
	From,
	Line,
	Peek,
	Phase,
	PictureRef,
	PlanItem,
	WaitOn,
} from "./wire.ts";

/**
 * `cut`: the turn ended before the call did. `stopped`: the person's Stop ended it (the view's word; the events do not
 * say it). `unknown`: the engine did not say how it ended. None of them is a success.
 */
export type CallStatus = "running" | "ok" | "failed" | "cut" | "stopped" | "unknown";

type Of<T extends Event["type"]> = Extract<Event, { type: T }>;
interface Base {
	/** Unique in its turn. */
	id: string;
	/** Where it stands: the number of its first event; half past it for text written after that event. */
	ord: number;
	/** The child agent it belongs to. */
	parent?: string;
}
export type ToolItem = Base & {
	kind: "tool";
	callId: string;
	tool: string;
	summary?: string;
	/** What hostd says the call does, and to what when the summary does not say it. */
	verb?: string;
	object?: string;
	status: CallStatus;
	startedAt: number;
	endedAt?: number;
	ms?: number;
	files: FileDelta[];
	/** Project chat only: what it was asked and what it answered. */
	input?: Record<string, unknown>;
	output?: string;
	/** The whole subject, when the conversation's folder was taken off it (`folder.ts`). */
	full?: string;
	/** The last lines of a call that runs. */
	peek?: string[];
};
export type PictureItem = Base & { kind: "picture"; picture: PictureRef; callId?: string; at: number };
export type MessageItem = Base & {
	kind: "message";
	text: string;
	/** When it was first heard. */
	at: number;
	/** The turn's answer, as the engine's adapter said. */
	last: boolean;
	truncated: boolean;
	/** The `message` event arrived: live chunks no longer change it. */
	settled: boolean;
};
export type ReasoningItem = Base & { kind: "reasoning"; done: boolean; startedAt: number; ms?: number };
export type ChildItem = Base &
	Omit<Of<"child">, "type" | "id" | "kind" | "parent"> & {
		kind: "child";
		childKind: Of<"child">["kind"];
		startedAt: number;
		endedAt?: number;
	};
export type ApprovalItem = Base & {
	kind: "approval";
	tool: string;
	expiresAt: number;
	heldAt: number;
	/** What "allow for this session" would allow, in the engine's words; absent when it offers no such choice. */
	rule?: string;
	/** The call that waits, when the engine names it. */
	callId?: string;
	decision?: string;
	source?: string;
	/** hostd's name for who answered: the client, or the person on a shared server. */
	by?: string;
	/** What the person said with a no. */
	reason?: string;
	resolvedAt?: number;
};
export type NoticeItem = Base & { kind: "notice"; code: string; params: Record<string, string>; at: number };
export type PlanEntry = Base & { kind: "plan"; items: PlanItem[] };
export type QuestionItem = Base & { kind: "question"; open: boolean; at: number };
/** What the person said while the turn ran. */
export type SaidItem = Base & {
	kind: "said";
	text: string;
	images: PictureRef[];
	at: number;
	/** Absent: the agent has it. */
	state?: "queued" | "unknown";
	/** Another agent's words. */
	from?: From;
};
export type Item =
	| ToolItem
	| SaidItem
	| MessageItem
	| ReasoningItem
	| ChildItem
	| ApprovalItem
	| NoticeItem
	| PlanEntry
	| QuestionItem
	| PictureItem;

export interface Turn {
	id: string;
	seq: number;
	gen: number;
	/** Lines that arrived before one that comes earlier, oldest first: not applied, not shown. */
	held: readonly Line[];
	items: readonly Item[];
	phase?: Phase;
	waitingOn?: WaitOn;
	startedAt?: number;
	endedAt?: number;
	/** When the newest line was written: since when the engine has said nothing new. */
	at?: number;
	/** Since when the engine is silent. */
	stalledSince?: number;
	retry?: Omit<Of<"retrying">, "type"> & { at: number };
	/** When the engine said its usage limit ends; kept after the turn gives up. Milliseconds. */
	resetsAt?: number;
	compactingSince?: number;
	/** The final reply a `text` event carried (a hostd without `message` events). */
	reply?: string;
	context?: { used: number; max: number };
	/** Offsets of the live messages, to place the next chunk. */
	live?: TaskText;
}

export interface Thread {
	/** In the order first heard of. */
	turns: readonly Turn[];
}

export const emptyThread = (): Thread => ({ turns: [] });

/** More out-of-order lines than this are dropped: the replay the gap asks for brings them again. */
const MAX_HELD = 500;

const emptyTurn = (id: string, gen = 0): Turn => ({ id, seq: 0, gen, held: [], items: [] });

const isSettled = (phase: Phase | undefined) =>
	phase === "done" || phase === "failed" || phase === "cancelled";

function put(items: readonly Item[], item: Item, at: number): readonly Item[] {
	const next = items.slice();
	if (at < 0) {
		const before = next.findLastIndex((i) => i.ord <= item.ord);
		next.splice(before + 1, 0, item);
	} else next[at] = item;
	return next;
}

const find = (items: readonly Item[], kind: Item["kind"], id: string) =>
	items.findLastIndex((i) => i.kind === kind && i.id === id);

function toolStarted(t: Turn, e: Of<"tool_started">, line: Line): Turn {
	const open = t.items.some((i) => i.kind === "tool" && i.callId === e.callId && i.status === "running");
	// The same id again while its row runs is the same call; after it ended, an engine that numbers calls per process.
	if (open) return t;
	const reused = find(t.items, "tool", e.callId) >= 0;
	const item: ToolItem = {
		kind: "tool",
		id: reused ? `${e.callId}~${line.seq}` : e.callId,
		callId: e.callId,
		ord: line.seq,
		tool: e.tool,
		status: "running",
		startedAt: line.ts,
		files: [],
		...(e.summary ? { summary: e.summary } : {}),
		...(e.parent ? { parent: e.parent } : {}),
		...(e.detail?.input ? { input: e.detail.input } : {}),
		...(e.verb ? { verb: e.verb } : {}),
		...(e.object ? { object: e.object } : {}),
	};
	return { ...t, items: put(t.items, item, -1) };
}

/** The same bytes are one picture in a turn. */
function pictured(t: Turn, picture: PictureRef, line: Line, callId?: string, parent?: string): Turn {
	if (find(t.items, "picture", picture.hash) >= 0) return t;
	const item: PictureItem = {
		kind: "picture",
		id: picture.hash,
		ord: line.seq,
		at: line.ts,
		picture,
		...(callId ? { callId } : {}),
		...(parent ? { parent } : {}),
	};
	return { ...t, items: put(t.items, item, -1) };
}

function toolEnded(t: Turn, e: Of<"tool_ended">, line: Line): Turn {
	const at = t.items.findLastIndex(
		(i) => i.kind === "tool" && i.callId === e.callId && i.status === "running",
	);
	const held = at < 0 ? undefined : (t.items[at] as ToolItem);
	const item: ToolItem = {
		...(held ?? { kind: "tool", id: e.callId, callId: e.callId, ord: line.seq, startedAt: line.ts }),
		tool: held?.tool || e.tool,
		status: e.ok === null ? "unknown" : e.ok ? "ok" : "failed",
		files: e.files,
		endedAt: line.ts,
		...(e.ms === undefined ? {} : { ms: e.ms }),
		...(e.summary && !held?.summary ? { summary: e.summary } : {}),
		...(e.parent ? { parent: e.parent } : {}),
	} as ToolItem;
	delete item.peek;
	if (e.detail?.output !== undefined) item.output = e.detail.output;
	// Its start was not seen: a finished row, under a key no earlier call took.
	if (at < 0 && find(t.items, "tool", item.id) >= 0) item.id = `${e.callId}~${line.seq}`;
	let turn = { ...t, items: put(t.items, item, at) };
	for (const picture of e.pictures ?? []) turn = pictured(turn, picture, line, item.id, e.parent);
	return turn;
}

function message(t: Turn, e: Of<"message">, line: Line): Turn {
	const at = find(t.items, "message", e.id);
	const held = at < 0 ? undefined : (t.items[at] as MessageItem);
	const said = withoutAction(e.text);
	const item: MessageItem = {
		kind: "message",
		id: e.id,
		ord: held?.ord ?? line.seq,
		at: held?.at ?? line.ts,
		// The wire cuts a settled message; the text heard live may be longer.
		text: e.truncated && held && held.text.startsWith(said) ? held.text : said,
		last: e.last,
		truncated: e.truncated,
		settled: true,
		...(e.parent ? { parent: e.parent } : {}),
	};
	return { ...t, items: put(t.items, item, at) };
}

function child(t: Turn, e: Of<"child">, line: Line): Turn {
	const at = find(t.items, "child", e.id);
	const held = at < 0 ? undefined : (t.items[at] as ChildItem);
	const { type: _type, kind: childKind, ...rest } = e;
	const ended = e.state === "done" || e.state === "failed" || e.state === "cancelled";
	const item: ChildItem = {
		...held,
		...rest,
		kind: "child",
		childKind,
		ord: held?.ord ?? line.seq,
		startedAt: held?.startedAt ?? line.ts,
		...(ended ? { endedAt: held?.endedAt ?? line.ts } : {}),
	};
	if (!ended) delete item.endedAt;
	return { ...t, items: put(t.items, item, at) };
}

function phase(t: Turn, e: Of<"phase">, line: Line): Turn {
	let items = t.items;
	const asked = e.phase === "waiting" && e.on === "question";
	const open = items.findLastIndex((i) => i.kind === "question" && i.open);
	if (asked && open < 0)
		items = put(items, { kind: "question", id: `q${line.seq}`, ord: line.seq, open: true, at: line.ts }, -1);
	else if (!asked && open >= 0) items = put(items, { ...(items[open] as QuestionItem), open: false }, open);
	const settled = isSettled(e.phase);
	// What the turn never heard the end of did not succeed.
	if (settled)
		items = items.map((i) =>
			i.kind === "tool" && i.status === "running"
				? { ...i, status: "cut" }
				: i.kind === "reasoning" && !i.done
					? { ...i, done: true }
					: i.kind === "approval" && i.decision === undefined
						? { ...i, decision: "closed", resolvedAt: line.ts }
						: i,
		);
	const { waitingOn: _w, endedAt: _e, compactingSince, ...rest } = t;
	return {
		...rest,
		items,
		phase: e.phase,
		...(e.phase === "waiting" && e.on ? { waitingOn: e.on } : {}),
		...(e.phase === "running" && t.startedAt === undefined && !line.untimed ? { startedAt: line.ts } : {}),
		...(settled ? (line.untimed ? {} : { endedAt: line.ts }) : compactingSince ? { compactingSince } : {}),
	};
}

/** A held call is one item, answered in place; an answer whose hold was not seen is still a line. */
function approval(t: Turn, e: Of<"approval_held" | "approval_resolved">, line: Line): Turn {
	const at = find(t.items, "approval", e.req);
	if (e.type === "approval_held") {
		if (at >= 0) return t;
		const item: ApprovalItem = {
			kind: "approval",
			id: e.req,
			ord: line.seq,
			tool: e.tool,
			expiresAt: e.expiresAt,
			heldAt: line.ts,
			...(e.rule ? { rule: e.rule } : {}),
			...(e.callId ? { callId: e.callId } : {}),
		};
		return { ...t, items: put(t.items, item, -1) };
	}
	const held = at < 0 ? undefined : (t.items[at] as ApprovalItem);
	const item: ApprovalItem = {
		...(held ?? { kind: "approval", id: e.req, ord: line.seq, tool: "", expiresAt: 0, heldAt: line.ts }),
		decision: e.decision,
		source: e.source,
		...(e.by ? { by: e.by } : {}),
		...(e.reason ? { reason: e.reason } : {}),
		resolvedAt: line.ts,
	};
	return { ...t, items: put(t.items, item, at) };
}

function event(t: Turn, line: Line): Turn {
	const e = line.event;
	switch (e.type) {
		case "tool_started":
			return toolStarted(t, e, line);
		case "tool_ended":
			return toolEnded(t, e, line);
		case "message":
			return message(t, e, line);
		case "child":
			return child(t, e, line);
		case "picture":
			return pictured(t, e.picture, line, e.callId, e.parent);
		case "phase":
			return phase(t, e, line);
		case "said": {
			const { type: kind, ...words } = e;
			const at = find(t.items, kind, e.id);
			// Said again with what became of it: it stays where it was said.
			const { ord, at: when } = at < 0 ? { ord: line.seq, at: line.ts } : (t.items[at] as SaidItem);
			return { ...t, items: put(t.items, { kind, ...words, ord, at: when }, at) };
		}
		case "text":
			return { ...t, reply: withoutAction(e.text) };
		case "context":
			return { ...t, context: { used: e.used, max: e.max } };
		case "retrying": {
			const { type: _type, ...retry } = e;
			const until = retry.resetsAt === undefined ? {} : { resetsAt: retry.resetsAt };
			return { ...t, ...until, retry: { ...retry, at: line.ts } };
		}
		case "stalled":
			return { ...t, stalledSince: line.ts - e.secs * 1000 };
		case "plan": {
			const at = find(t.items, "plan", "plan");
			const ord = at < 0 ? line.seq : t.items[at]!.ord;
			return { ...t, items: put(t.items, { kind: "plan", id: "plan", ord, items: e.items }, at) };
		}
		case "reasoning": {
			const at = find(t.items, "reasoning", e.id);
			const held = at < 0 ? undefined : (t.items[at] as ReasoningItem);
			const item: ReasoningItem = {
				kind: "reasoning",
				id: e.id,
				ord: held?.ord ?? line.seq,
				startedAt: held?.startedAt ?? line.ts,
				done: e.done || (held?.done ?? false),
				...(e.ms === undefined ? {} : { ms: e.ms }),
			};
			return { ...t, items: put(t.items, item, at) };
		}
		case "approval_held":
		case "approval_resolved":
			return approval(t, e, line);
		case "notice": {
			if (e.code === "compaction") {
				const { compactingSince: _since, ...rest } = t;
				if (e.params.state === "start") return { ...rest, compactingSince: line.ts };
				// The end is what stays in the thread: "context compacted".
				t = rest;
			}
			const item: NoticeItem = {
				kind: "notice",
				id: `n${line.seq}`,
				ord: line.seq,
				code: e.code,
				params: e.params,
				at: line.ts,
			};
			return { ...t, items: put(t.items, item, -1) };
		}
		case "unknown":
			return t;
	}
}

/** The next line in order. */
function step(t: Turn, line: Line): Turn {
	const e = line.event;
	if (e.type !== "stalled" && e.type !== "unknown") {
		// Anything the engine says is the proof that it moved again.
		if (t.stalledSince !== undefined) {
			const { stalledSince: _quiet, ...rest } = t;
			t = rest;
		}
		if (t.retry && e.type !== "retrying" && e.type !== "context") {
			const { retry: _retry, ...rest } = t;
			t = rest;
		}
	}
	return { ...event(t, line), seq: line.seq, gen: line.gen, at: line.ts };
}

function foldLine(t: Turn, line: Line): { turn: Turn; gap: boolean } {
	if (line.gen < t.gen) return { turn: t, gap: false };
	if (line.seq <= t.seq) {
		if (line.gen === t.gen) return { turn: t, gap: false };
		// Hostd restarted with its events file full and numbers again from the start (#984).
		const fresh = { ...emptyTurn(t.id, line.gen), seq: line.seq - 1 };
		return { turn: step(fresh, line), gap: false };
	}
	if (line.seq > t.seq + 1) {
		const at = t.held.findIndex((h) => h.seq >= line.seq);
		if (t.held[at]?.seq === line.seq) return { turn: t, gap: true };
		const held = t.held.slice();
		held.splice(at < 0 ? held.length : at, 0, line);
		return { turn: { ...t, held: held.slice(0, MAX_HELD) }, gap: true };
	}
	let turn = step(t, line);
	while (turn.held.length && turn.held[0]!.seq <= turn.seq + 1) {
		const [next, ...held] = turn.held;
		turn = next!.seq > turn.seq ? step({ ...turn, held }, next!) : { ...turn, held };
	}
	return { turn, gap: turn.held.length > 0 };
}

function replace(thread: Thread, id: string, fold: (t: Turn) => { turn: Turn; gap: boolean }) {
	const at = thread.turns.findLastIndex((t) => t.id === id);
	const held = at < 0 ? emptyTurn(id) : thread.turns[at]!;
	const { turn, gap } = fold(held);
	if (turn === held) return { thread, gap };
	const turns = thread.turns.slice();
	turns[at < 0 ? turns.length : at] = turn;
	return { thread: { turns }, gap };
}

/** The last lines of a running call; for a call that is not running it changes nothing. */
export function applyPeek(thread: Thread, peek: Peek): Thread {
	return replace(thread, peek.turn, (t) => {
		const at = t.items.findLastIndex(
			(i) => i.kind === "tool" && i.callId === peek.callId && i.status === "running",
		);
		if (at < 0) return { turn: t, gap: false };
		return {
			turn: { ...t, items: put(t.items, { ...(t.items[at] as ToolItem), peek: peek.lines }, at) },
			gap: false,
		};
	}).thread;
}

/** `gap`: a line is missing before this one; the caller reads the turn again from `seq`. */
export function applyLine(thread: Thread, line: Line): { thread: Thread; gap: boolean } {
	return replace(thread, line.turn, (t) => foldLine(t, line));
}

/** `gap`: the chunk starts after what is held; the caller reads the message's text again. */
export function applyChunk(thread: Thread, chunk: Chunk): { thread: Thread; gap: boolean } {
	return replace(thread, chunk.turn, (t) => {
		const at = find(t.items, "message", chunk.message_id);
		const held = at < 0 ? undefined : (t.items[at] as MessageItem);
		if (held?.settled) return { turn: t, gap: false };
		const { state, gap } = growText(t.live, { ...chunk, task_id: chunk.turn, crewmate_id: "" });
		if (state === t.live || gap) return { turn: t, gap };
		const grown = state.messages.find((m) => m.id === chunk.message_id)!;
		const item: MessageItem = {
			kind: "message",
			id: chunk.message_id,
			ord: held?.ord ?? (chunk.after_seq > 0 ? chunk.after_seq : t.seq) + 0.5,
			at: held?.at ?? t.at ?? 0,
			text: withoutAction(grown.text),
			last: false,
			truncated: grown.truncated,
			settled: false,
		};
		return { turn: { ...t, live: state, items: put(t.items, item, at) }, gap: false };
	});
}
