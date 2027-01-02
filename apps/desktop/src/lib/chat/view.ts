/**
 * Owns: what a turn looks like, derived from its items and what the place knows (contract §3, T1-T10): the header, the
 * blocks, the one live row, what runs and where the plan stands. Pure; words are in `words.ts`.
 */
import { checksOf, type Check } from "./checks.ts";
import type {
	ApprovalItem,
	ChildItem,
	Item,
	MessageItem,
	NoticeItem,
	PictureItem,
	ToolItem,
	Turn,
} from "./model.ts";
import { inFolder } from "./folder.ts";
import { beforeOf } from "./pictures.ts";
import { categoryOf, isPlanTool, nativeOf, type Category } from "./tools.ts";
import type { FileDelta, From, Phase, PictureRef, PlanItem, WaitOn } from "./wire.ts";

export interface Question {
	question: string;
	options: { key: string; title: string; detail?: string }[];
	/** More than one option may be chosen. */
	multi?: boolean;
	answer?: {
		text: string;
		by?: string;
		at?: number;
		/** Each question's own answer, for a card that asked several. */
		each?: { question: string; text: string }[];
	};
}

/** Why a turn has not started: hostd's code, and the turn it waits behind. */
export interface Stage {
	code: string;
	since?: number;
	after?: string;
	/** Its place among what runs next, from 1, where the place knows it: said instead of a bare "Queued". */
	place?: number;
}

/** A folder the person has not trusted: what starting an engine in it would run. */
export interface Trust {
	folder: string;
	/** `hook`, `mcp`, `env`, `allow`, `helper`, `extension`, `config`; `new`: not there when it was last trusted. */
	runs: { kind: string; name: string; command?: string; file?: string; new?: boolean }[];
	/** It was trusted before and what runs has changed. */
	changed?: boolean;
}

export interface Sent {
	/** Another agent wrote it: it is drawn as theirs, never as the person's. */
	from?: From;
	/** Who it went to, where that is not everyone. */
	to?: string;
	text: string;
	/** Who wrote it, when more than one person can. */
	author?: string;
	at?: number;
	/** The pictures sent with it. */
	images?: PictureRef[];
	/** The names of the other files whose contents went with it. */
	files?: string[];
	/** Delivery, for a message the engine has not taken yet. `read` is not shown. */
	state?: "sending" | "queued" | "read" | "failed" | "unknown" | "waiting_trust";
	/** The turn's live line already says it waits: the bubble does not say it again. */
	quiet?: boolean;
	/** How far the newest message got while nothing answers it: with hostd (`sent`), or with the engine (`got`). */
	receipt?: "sent" | "got";
	error?: string;
}

/** A line of the place's own that stands among the turn's items at its time. */
export interface Mark {
	id: string;
	at: number;
}

/** What a place knows of a turn besides its events (the crew task, or the project chat's prompt). */
export interface TurnInput {
	id: string;
	sent?: Sent;
	/** The settled phase of a turn whose events are gone, or of one that has none yet. */
	phase?: Phase;
	/** The engine died under this turn (a freeze, a kill, a restart): its events stop short and it can be continued. */
	cut?: boolean;
	/** Said in a terminal, and brought back with the session. */
	terminal?: boolean;
	stage?: Stage;
	stopping?: boolean;
	/** The engine's name for a person ("omp", "Claude Code"): the live row says who is starting or silent. */
	engine?: string;
	/** The turn's final reply as the place holds it. */
	reply?: string;
	/** The whole final reply, where the thread shows only a shortened one: what a copy takes. */
	whole?: string;
	ask?: Question;
	/** Every question of the turn, in the order asked, the answered ones with their answer. */
	questions?: Question[];
	/** What a waiting turn waits on, for a place with no phase events. */
	waiting?: WaitOn;
	/** The place has rows of its own before the message, or after the last block (`ThreadSnippets`). */
	before?: boolean;
	after?: boolean;
	/** Oldest first. */
	marks?: readonly Mark[];
	/** Nothing is started and the message waits until the person says yes. */
	trust?: Trust;
	/** A later message waits on the same trust and its turn shows the one card. */
	trustBelow?: boolean;
	/** Why it failed, in the app's words; `detail` is the engine's own, shown on demand. */
	error?: { title: string; detail?: string };
}

export interface ViewOptions {
	/** The setting "Keep steps open": nothing folds. */
	keepOpen?: boolean;
	/** The server (or the engine) is not reachable: nothing that was running is drawn as moving. */
	offline?: boolean;
	/** What waits for the person stands above the message box: the thread does not draw it again. */
	docked?: boolean;
	/** The conversation's folder: paths under it are read from it. */
	folder?: string | undefined;
}

export interface Count {
	category: Category;
	n: number;
}
export interface FileTotal {
	count: number;
	added: number;
	removed: number;
}

export type Block =
	/** `joined`: said while the turn ran, and part of it. */
	| { kind: "sent"; key: string; sent: Sent; joined?: true }
	| { kind: "message"; key: string; item: MessageItem }
	| {
			kind: "group";
			key: string;
			calls: ToolItem[];
			counts: Count[];
			failed: ToolItem[];
			pictures?: PictureRef[];
	  }
	| { kind: "call"; key: string; call: ToolItem; pictures?: PictureRef[] }
	/** Settled pictures with no step's line of their own, and a folded turn's: never inside a fold. */
	| { kind: "strip"; key: string; pictures: PictureRef[] }
	/** What a running turn looks at, the newest large; `history` holds every picture of the turn, to compare with. */
	| {
			kind: "stage";
			key: string;
			pictures: PictureRef[];
			history: PictureRef[];
			target?: string;
			origin: string;
			at: number;
	  }
	| { kind: "fold"; key: string; steps: number; ms?: number; blocks: Block[] }
	| { kind: "child"; key: string; item: ChildItem; now?: ToolItem; said?: string }
	| { kind: "approval"; key: string; item: ApprovalItem; subject?: string }
	| {
			kind: "question";
			key: string;
			ask: Question;
			open: boolean;
			cut?: boolean;
			unanswered?: boolean;
	  }
	| { kind: "notice"; key: string; item: NoticeItem }
	| { kind: "plan"; key: string; items: PlanItem[] }
	| {
			kind: "files";
			key: string;
			files: FileDelta[];
			total: FileTotal;
			checks: Check[];
			/** The turn's calls: what a file's change is read from. */
			calls: ToolItem[];
	  }
	/** `unconfirmed`: nothing of the turn proves the engine got the message, so sending it again is the way out. */
	| { kind: "cut"; key: string; unconfirmed?: true }
	| { kind: "before" | "after"; key: string }
	| { kind: "mark"; key: string; id: string }
	| { kind: "trust"; key: string; trust: Trust }
	| { kind: "error"; key: string; error: NonNullable<TurnInput["error"]> };

export type Header =
	| { state: "working"; since?: number }
	| { state: "away" }
	| { state: "worked" | "stopped" | "failed" | "cut"; ms?: number };

/** `files`: what the turn changed so far. */
export type Live = { files?: FileTotal } & (
	| { kind: "needs"; what: "approval" | "question" | "card"; since?: number }
	| { kind: "stopping" }
	| { kind: "offline" }
	| {
			kind: "waiting";
			code: string;
			since?: number;
			after?: string;
			who?: string[];
			place?: number;
	  }
	| {
			kind: "retrying";
			why: string;
			attempt: number;
			max: number;
			retryAt: number;
			resetsAt?: number;
	  }
	| { kind: "compacting"; since?: number }
	/** `calls`: every call running at once, the newest first. */
	| { kind: "call"; call: ToolItem; calls: ToolItem[]; since: number }
	| { kind: "writing" }
	| { kind: "silent"; since: number; engine?: string }
	| { kind: "starting"; engine: string }
	| { kind: "thinking"; since?: number; engine?: string }
	| { kind: "working"; since?: number; engine?: string }
);

export interface TurnView {
	id: string;
	header?: Header;
	blocks: Block[];
	/** Present while the turn is not over: the last row. */
	live?: Live;
	/** Child agents the events say are alive. */
	running: ChildItem[];
	plan?: { at: number; total: number; text: string };
}

const isSettled = (phase: Phase | undefined) =>
	phase === "done" || phase === "failed" || phase === "cancelled";
const alive = (c: ChildItem) => c.state === "running" || c.state === "waiting";

export function countsOf(calls: readonly ToolItem[]): Count[] {
	const by = new Map<Category, Set<string>>();
	for (const c of calls) {
		const category = nativeOf(c) ? "other" : categoryOf(c.tool, c.verb);
		let seen = by.get(category);
		if (!seen) by.set(category, (seen = new Set()));
		// Files are counted once however often they are looked at; every command and search counts.
		seen.add((category === "read" || category === "edit") && c.summary ? c.summary : c.id);
	}
	return [...by].map(([category, seen]) => ({ category, n: seen.size }));
}

export function filesOf(calls: Iterable<ToolItem>): FileDelta[] {
	const by = new Map<string, FileDelta>();
	for (const call of calls) {
		if (call.status === "failed") continue;
		for (const f of call.files) {
			// A note to another agent or a page of the engine's own is no file (`agent://Name`).
			if (/^(?!file:)[a-z][a-z0-9+.-]*:\/\//i.test(f.path)) continue;
			const held = by.get(f.path);
			if (!held) {
				by.set(f.path, { ...f });
				continue;
			}
			// A file made in this turn stays new however often it is edited after.
			if (!(held.op === "added" && f.op === "edited")) held.op = f.op;
			if (f.added !== undefined) held.added = (held.added ?? 0) + f.added;
			if (f.removed !== undefined) held.removed = (held.removed ?? 0) + f.removed;
		}
	}
	return [...by.values()];
}

const totalOf = (files: FileDelta[]): FileTotal => ({
	count: files.length,
	added: files.reduce((n, f) => n + (f.added ?? 0), 0),
	removed: files.reduce((n, f) => n + (f.removed ?? 0), 0),
});

/**
 * The pictures of a running step, and the ones nothing was done after yet. Once the agent goes on they are small, on the
 * line of their step: the thread is for what happens now, and the newest one stays over the message box (`Assets`).
 */
function onStage(items: readonly Item[], live: boolean): Set<PictureItem> {
	/** The newest first. */
	const out = new Set<PictureItem>();
	if (!live) return out;
	const running = new Set(items.filter((i) => i.kind === "tool" && i.status === "running").map((i) => i.id));
	let trailing = true;
	for (let i = items.length - 1; i >= 0; i--) {
		const item = items[i]!;
		if (item.kind === "picture") {
			if (trailing || (item.callId && running.has(item.callId))) out.add(item);
		} else if (item.kind === "message" || item.kind === "tool") trailing = false;
	}
	return out;
}

/** Adjacent calls as one block: a sentence, or the call itself when there is only one. */
function stepBlock(calls: ToolItem[]): Block {
	if (calls.length === 1) return { kind: "call", key: calls[0]!.id, call: calls[0]! };
	return {
		kind: "group",
		key: calls[0]!.id,
		calls,
		counts: countsOf(calls),
		failed: calls.filter((c) => c.status === "failed"),
	};
}

/** The call a card holds: the one the engine names, else the newest of its tool before the card. */
export const heldCall = (items: readonly Item[], tool: string, ord: number, callId?: string) =>
	items.findLast(
		(i): i is ToolItem =>
			i.kind === "tool" && (callId ? i.callId === callId : i.tool === tool && i.ord <= ord),
	);

/** The calls a no, or no answer, kept from running: the receipt says it, so no "failed" row stands beside it. */
function refusedCalls(items: readonly Item[]) {
	const out = new Set<Item>();
	for (const i of items) {
		if (i.kind !== "approval" || !["deny", "timeout", "closed"].includes(i.decision!)) continue;
		const call = heldCall(items, i.tool, i.ord, i.callId);
		if (call && call.status !== "ok") out.add(call);
	}
	return out;
}

/** A held call with what it was asked to do. */
function approvalBlock(item: ApprovalItem, items: readonly Item[]): Block {
	const subject = heldCall(items, item.tool, item.ord, item.callId)?.summary;
	return { kind: "approval", key: `a:${item.id}`, item, ...(subject ? { subject } : {}) };
}

/** The message with its delivery, and its receipt only while it is news: a turn that did something, or is over, shows that it was read. */
function deliveredOf(
	said: Sent,
	input: TurnInput,
	items: readonly Item[],
	header: Header | undefined,
	o: ViewOptions,
): Sent {
	const { receipt, ...sent } = deliveryOf(said, input, items);
	const working = header?.state === "working" && !o.offline;
	return receipt && working && !items.length && !sent.state ? { ...sent, receipt } : sent;
}

/** What the turn itself proves about its message: an answer or a call says it was read; a folder not trusted holds it. */
function deliveryOf(sent: Sent, input: TurnInput, items: readonly Item[]): Sent {
	if (input.trust) {
		// The card says why; the bubble only says it waits.
		const { error: _, ...held } = sent;
		return { ...held, state: "waiting_trust" };
	}
	// Being looked at is the first thing that happens: nothing is ahead of it.
	if (input.stage?.code === "checking_engine" && sent.state === "queued") {
		const { state: _, ...first } = sent;
		return first;
	}
	const answered = items.some((i) => i.kind === "tool" || i.kind === "message" || i.kind === "reasoning");
	if (!answered || !sent.state || sent.state === "read") return sent;
	const { error: _, ...delivered } = sent;
	return { ...delivered, state: "read" };
}

function stageBlock(stage: PictureItem[], history: PictureRef[]): Block {
	const { picture, at } = stage.at(-1)!;
	return {
		kind: "stage",
		key: "stage",
		pictures: stage.map((p) => p.picture),
		history,
		origin: picture.origin,
		at,
		...(picture.target ? { target: picture.target } : {}),
	};
}

/** How long before the end of a stopped turn a call's failure is still the stop's doing. */
const STOP_MS = 2000;

/**
 * The calls of a turn the person stopped. What had not ended was stopped, and so was what the engine reported as failed
 * on its way out: at the very end, with nothing said or done after it.
 */
function stopped(items: readonly Item[], endedAt: number | undefined): Item[] {
	let last = true;
	const out = items.slice();
	for (let i = out.length - 1; i >= 0; i--) {
		const item = out[i]!;
		if (item.kind === "message") last = false;
		if (item.kind !== "tool") continue;
		const byStop =
			last && item.status === "failed" && endedAt !== undefined && (item.endedAt ?? 0) >= endedAt - STOP_MS;
		if (item.status === "running" || item.status === "cut" || byStop) out[i] = { ...item, status: "stopped" };
		last = false;
	}
	return out;
}

/** A child's row, with what it does now and the last line it said. */
const childBlock = (item: ChildItem, now: ToolItem | undefined, said: string | undefined): Block => ({
	kind: "child",
	key: `c:${item.id}`,
	item,
	...(now ? { now } : {}),
	...(said === undefined ? {} : { said }),
});

/** What died with the turn: a call that ran, and a card nobody had answered (hostd closes it as a timeout of no one). */
function cutItem(i: Item): Item {
	if (i.kind === "tool" && i.status === "running") return { ...i, status: "cut" };
	if (i.kind === "question") return { ...i, open: false };
	if (i.kind === "approval" && (i.decision === undefined || i.decision === "closed" || i.source === "none"))
		return { ...i, decision: "cut" };
	return i;
}

/** The n-th wait on a question is the n-th question; a place that holds one only means the newest wait. */
function questionsOfTurn(items: readonly Item[], input: TurnInput) {
	const waits = items.filter((i) => i.kind === "question").length;
	const asks: (Question | undefined)[] =
		input.questions ?? Array.from({ length: waits }, (_, n) => (n === waits - 1 ? input.ask : undefined));
	return { waits, asks };
}

/** Questions the place knows of whose wait is not in the events: gone, never sent, or not replayed. */
function unmatchedQuestions(
	input: TurnInput,
	waits: number,
	asked: number,
	phase: Phase | undefined,
): Block[] {
	const over = isSettled(phase);
	const unmatched = input.questions?.slice(asked) ?? (!waits && input.ask ? [input.ask] : []);
	return unmatched.flatMap((ask, n) =>
		ask.answer || !over || input.cut ? [questionBlock(`q${n}`, ask, !ask.answer, input, phase)] : [],
	);
}

/** `cut`: nobody answered it and nobody can, the turn was cut. `unanswered`: the person stopped the turn at it. */
function questionBlock(
	key: string,
	ask: Question,
	open: boolean,
	input: TurnInput,
	phase: Phase | undefined,
): Block {
	if (phase === "cancelled" && !ask.answer && !input.cut)
		return { kind: "question", key, ask, open: false, unanswered: true };
	return input.cut && !ask.answer
		? { kind: "question", key, ask, open: false, cut: true }
		: { kind: "question", key, ask, open };
}

/** What the rows need to know of the whole turn before the first one: each child's last call and words, and the pictures. */
function surveyOf(items: readonly Item[], staged: ReadonlySet<Item>, compared: PictureRef | undefined) {
	const now = new Map<string, ToolItem>();
	const said = new Map<string, string>();
	const stage: PictureItem[] = [];
	const byCall = new Map<string, PictureRef[]>();
	for (const i of items) {
		if (i.kind === "tool" && i.status === "running" && i.parent) now.set(i.parent, i);
		if (i.kind === "message" && i.parent) said.set(i.parent, i.text.trimEnd().split("\n").at(-1)!);
		if (i.kind === "picture" && staged.has(i)) stage.push(i);
		else if (i.kind === "picture" && i.callId && i.picture !== compared)
			byCall.set(i.callId, [...(byCall.get(i.callId) ?? []), i.picture]);
	}
	return { now, said, stage, byCall };
}

/** The helpers of a turn, and the calls that started them: an engine may name a helper apart from its call. */
function helpersOf(items: readonly Item[]) {
	const kids = items.filter((i) => i.kind === "child");
	return { children: new Set(kids.map((i) => i.id)), spawned: new Set(kids.map((i) => i.parent)) };
}

/** When an item happened; a plan has no time of its own. */
const timeOf = (i: Item) =>
	i.kind === "tool" || i.kind === "reasoning" || i.kind === "child"
		? i.startedAt
		: i.kind === "approval"
			? i.heldAt
			: i.kind === "plan"
				? undefined
				: i.at;

const markBlock = ({ id }: Mark): Block => ({ kind: "mark", key: `x:${id}`, id });

/** The items of a turn as blocks, in order. Words are never inside a group; what needs a person breaks one. */
function blocksOf(
	items: readonly Item[],
	input: TurnInput,
	folding: boolean,
	phase: Phase | undefined,
): Block[] {
	const over = isSettled(phase);
	const live = phase !== undefined && !over;
	const { children, spawned } = helpersOf(items);
	const inChild = (i: Item) => i.parent !== undefined && children.has(i.parent);
	const planned = items.some((i) => i.kind === "plan");
	const staged = onStage(items, live);
	const history = items.flatMap((i) => (i.kind === "picture" ? [i.picture] : []));
	// What stands under the comparison is in no strip while it does.
	const newest = [...staged].at(0)?.picture;
	const compared = newest && beforeOf(history, newest);
	const { now, said, stage, byCall } = surveyOf(items, staged, compared);
	const { waits, asks } = questionsOfTurn(items, input);
	let asked = 0;
	const refused = refusedCalls(items);
	const out: Block[] = [];
	let run: ToolItem[] = [];
	const withPictures = (block: Block, calls: ToolItem[]): Block => {
		const pictures = calls.flatMap((c) => byCall.get(c.id) ?? []);
		return pictures.length ? ({ ...block, pictures } as Block) : block;
	};
	const flush = () => {
		if (run.length) out.push(withPictures(stepBlock(run), run));
		run = [];
	};
	// Those from before the message stand above it (`viewTurn`).
	const marks = (input.marks ?? []).filter((k) => k.at >= (input.sent?.at ?? 0));
	let mark = 0;
	const marked = (until: number) => {
		while (mark < marks.length && marks[mark]!.at < until) {
			flush();
			out.push(markBlock(marks[mark++]!));
		}
	};
	for (const i of items) {
		const at = marks.length ? timeOf(i) : undefined;
		if (at !== undefined) marked(at);
		if (i.kind === "picture") {
			// A step's pictures ride on its line.
			if (i.callId || staged.has(i) || i.picture === compared) continue;
			flush();
			const last = out.at(-1);
			if (last?.kind === "strip") last.pictures.push(i.picture);
			else out.push({ kind: "strip", key: `p:${i.id}`, pictures: [i.picture] });
			continue;
		}
		if (inChild(i) || refused.has(i)) continue;
		if (i.kind === "tool") {
			// A running call is the live row's; the call that spawned a child is the child's row.
			if (
				i.status === "running" ||
				children.has(i.callId) ||
				spawned.has(i.callId) ||
				(planned && isPlanTool(i.tool))
			)
				continue;
			// In a turn that settled well the steps fold, but what failed stays in sight on its own.
			if (folding && i.status === "failed") out.push(withPictures({ kind: "call", key: i.id, call: i }, [i]));
			else run.push(i);
			continue;
		}
		if (i.kind === "reasoning") continue;
		if (i.kind === "plan") {
			out.push({ kind: "plan", key: "plan", items: i.items });
			continue;
		}
		flush();
		if (i.kind === "message") {
			if (i.text) out.push({ kind: "message", key: `m:${i.id}`, item: i });
		} else if (i.kind === "said") {
			const sent: Sent = { text: i.text, at: i.at, ...(i.images.length ? { images: i.images } : {}) };
			if (i.state) sent.state = i.state;
			if (i.from) sent.from = i.from;
			out.push({ kind: "sent", key: `s:${i.id}`, sent, ...(i.state ? {} : { joined: true }) });
		} else if (i.kind === "approval") out.push(approvalBlock(i, items));
		else if (i.kind === "child") out.push(childBlock(i, now.get(i.id), said.get(i.id)));
		else if (i.kind === "notice") out.push({ kind: "notice", key: i.id, item: i });
		else {
			const ask = asks[asked++];
			if (ask) out.push(questionBlock(i.id, ask, i.open, input, phase));
		}
	}
	marked(Infinity);
	flush();
	out.push(...unmatchedQuestions(input, waits, asked, phase));
	if (stage.length) out.push(stageBlock(stage, history));
	return out;
}

/** The reply the place holds, when no message of the events says it. */
function withReply(blocks: Block[], reply: string | undefined): Block[] {
	if (!reply) return blocks;
	const at = blocks.findLastIndex((b) => b.kind === "message");
	const last = blocks[at] as Extract<Block, { kind: "message" }> | undefined;
	if (last && reply.startsWith(last.item.text)) {
		if (reply.length === last.item.text.length) return blocks;
		// Cut on the wire: the place's copy is the whole one.
		blocks[at] = { ...last, item: { ...last.item, text: reply, last: true, truncated: false } };
	} else if (!last?.item.last) {
		const item: MessageItem = {
			kind: "message",
			id: "reply",
			ord: Number.MAX_SAFE_INTEGER,
			at: Number.MAX_SAFE_INTEGER,
			text: reply,
			last: true,
			truncated: false,
			settled: true,
		};
		blocks.push({ kind: "message", key: "m:reply", item });
	}
	return blocks;
}

/** Steps of a turn that settled well become one line right above its answer. */
function fold(blocks: Block[], ms: number | undefined): Block[] {
	const steps: Block[] = [];
	const rest: Block[] = [];
	for (const b of blocks) {
		if (b.kind === "group" || (b.kind === "call" && b.call.status !== "failed")) steps.push(b);
		else rest.push(b);
	}
	if (!steps.length) return blocks;
	const calls = steps.flatMap((b) => (b.kind === "group" ? b.calls : [(b as { call: ToolItem }).call]));
	let answer = rest.findLastIndex((b) => b.kind === "message" && b.item.last);
	if (answer < 0) answer = rest.findLastIndex((b) => b.kind === "message");
	const pictures = steps.flatMap((b) => ("pictures" in b ? (b.pictures ?? []) : []));
	const at = answer < 0 ? rest.length : answer;
	if (pictures.length) rest.splice(at, 0, { kind: "strip", key: "fold-pictures", pictures });
	rest.splice(at, 0, {
		kind: "fold",
		key: "fold",
		steps: calls.length,
		ms,
		// Folded away, their pictures are in the strip beside the fold.
		blocks: steps.map((b) => {
			const { pictures: _, ...bare } = b as Extract<Block, { kind: "call" }>;
			return bare;
		}),
	});
	return rest;
}

/** Exactly one, by priority (T2). */
function liveOf(
	turn: Turn | undefined,
	input: TurnInput,
	phase: Phase | undefined,
	o: ViewOptions,
): Live | undefined {
	if (phase === undefined || isSettled(phase)) return undefined;
	// The trust card says it; a second line about the same wait says nothing.
	if (input.trust) return undefined;
	const items = turn?.items ?? [];
	if (o.offline) return { kind: "offline" };
	const held = items.findLast((i) => i.kind === "approval" && i.decision === undefined) as
		ApprovalItem | undefined;
	if (held) return { kind: "needs", what: "approval", since: held.heldAt };
	const on = turn?.waitingOn ?? (phase === "waiting" ? input.waiting : undefined);
	const question = items.findLast((i) => i.kind === "question" && i.open);
	if (on === "question" || (input.ask && !input.ask.answer))
		return {
			kind: "needs",
			what: "question",
			...(question?.kind === "question" ? { since: question.at } : {}),
		};
	if (on === "card" || on === "call") return { kind: "needs", what: on === "card" ? "card" : "approval" };
	if (input.stopping) return { kind: "stopping" };
	if ((input.stage?.code === "checking_engine" || input.sent?.state === "sending") && input.engine)
		return { kind: "starting", engine: input.engine };
	if (input.stage) return { kind: "waiting", ...input.stage };
	if (phase === "queued") return { kind: "waiting", code: "queued" };
	// The helpers of this turn still at it; background work is not waited for.
	const helpers = items.filter(
		(i): i is ChildItem => i.kind === "child" && i.childKind !== "background" && alive(i),
	);
	const who = helpers.map((c) => c.name);
	if (on === "child") return { kind: "waiting", code: "child", since: turn?.at, who };
	const retry = turn?.retry;
	if (retry)
		return {
			kind: "retrying",
			why: retry.why,
			attempt: retry.attempt,
			max: retry.max,
			retryAt: retry.at + retry.delayMs,
			...(retry.resetsAt === undefined ? {} : { resetsAt: retry.resetsAt }),
		};
	if (turn?.compactingSince !== undefined) return { kind: "compacting", since: turn.compactingSince };
	const running = items.filter((i) => i.kind === "tool" && i.status === "running" && !i.parent) as ToolItem[];
	const call = running.at(-1);
	// Waiting is said by what it waits for, where this turn knows it.
	if (call && nativeOf(call)?.what === "waited") {
		const waited = items.filter((i): i is ChildItem => i.kind === "child" && alive(i));
		if (waited.length)
			return {
				kind: "waiting",
				code: "child",
				since: call.startedAt,
				who: waited.map((c) => (c.childKind === "background" ? c.title || c.name : c.name)),
			};
	}
	if (call) return { kind: "call", call, calls: running.reverse(), since: call.startedAt };
	const said = items.findLast((i) => !i.parent && i.kind !== "picture");
	if (said?.kind === "message" && !said.settled) return { kind: "writing" };
	if (turn?.stalledSince !== undefined)
		return {
			kind: "silent",
			since: turn.stalledSince,
			...(input.engine ? { engine: input.engine } : {}),
		};
	const by = input.engine ? { engine: input.engine } : {};
	if (items.some((i) => i.kind === "reasoning" && !i.done))
		return { kind: "thinking", since: turn?.at, ...by };
	// Nothing of its own to say while a helper of this turn works.
	if (who.length) return { kind: "waiting", code: "child", who };
	// Nothing of the engine heard yet.
	if (input.engine && !items.length && turn?.reply === undefined)
		return { kind: "starting", engine: input.engine };
	return { kind: "working", since: turn?.at, ...by };
}

function headerOf(turn: Turn | undefined, phase: Phase | undefined, offline: boolean): Header | undefined {
	if (phase === undefined || phase === "queued") return undefined;
	const { startedAt, endedAt } = turn ?? {};
	if (!isSettled(phase))
		return phase === "unknown"
			? undefined
			: offline
				? { state: "away" }
				: { state: "working", ...(startedAt ? { since: startedAt } : {}) };
	const state = phase === "done" ? "worked" : phase === "failed" ? "failed" : "stopped";
	// No duration when either end was not seen.
	const ms = startedAt && endedAt ? Math.max(0, endedAt - startedAt) : undefined;
	return { state, ...(ms === undefined || (ms < 1000 && state !== "worked") ? {} : { ms }) };
}

export function viewTurn(turn: Turn | undefined, input: TurnInput, o: ViewOptions = {}): TurnView {
	// The place's word wins once it says the turn is over: its events may have stopped short.
	let phase = isSettled(input.phase) ? input.phase : (turn?.phase ?? input.phase);
	// A cut turn ended with the engine: hostd closes it as failed and it is shown as cut. One that ran to the end is not.
	const cut = input.cut === true && !isSettled(input.phase) && turn?.phase !== "done";
	const seen = inFolder(turn?.items ?? [], o.folder);
	let items = seen;
	if (cut) {
		phase = "cancelled";
		items = items.map(cutItem);
	} else if (phase === "cancelled") items = stopped(items, turn?.endedAt);
	let header: Header | undefined = cut ? { state: "cut" } : headerOf(turn, phase, o.offline === true);
	// Under a second there is no time worth saying: only what was done.
	const brief = header?.state === "worked" && header.ms !== undefined && header.ms < 1000;
	const folding = phase === "done" && !o.keepOpen;
	let blocks = blocksOf(items, input, folding, phase);
	blocks = withReply(blocks, input.reply ?? (isSettled(phase) ? turn?.reply : undefined));
	if (o.docked)
		blocks = blocks.filter(
			(b) =>
				!(b.kind === "approval" && b.item.decision === undefined) &&
				!(b.kind === "question" && b.open && !b.ask.answer),
		);
	if (folding) blocks = fold(blocks, header?.state === "worked" && !brief ? header.ms : undefined);
	if (brief) header = undefined;
	if (isSettled(phase)) {
		const calls = items.filter((i) => i.kind === "tool");
		const files = filesOf(calls);
		if (files.length)
			blocks.push({
				kind: "files",
				key: "files",
				files,
				total: totalOf(files),
				checks: checksOf(calls),
				calls,
			});
	}
	const sent = input.sent && deliveredOf(input.sent, input, items, header, o);
	const unconfirmed = cut && sent?.state === "unknown";
	if (cut) blocks.push({ kind: "cut", key: "cut", ...(unconfirmed ? { unconfirmed } : {}) });
	if (input.error) blocks.push({ kind: "error", key: "error", error: input.error });
	if (input.trust && !input.trustBelow) blocks.push({ kind: "trust", key: "trust", trust: input.trust });
	if (sent) {
		// The card under the turn says what is known of an unconfirmed message: the bubble does not say it again.
		const { state: _, ...bare } = sent;
		blocks.unshift({ kind: "sent", key: "sent", sent: unconfirmed ? bare : sent });
	}

	const early = (input.marks ?? []).filter((k) => k.at < (input.sent?.at ?? 0));
	blocks.unshift(...early.map(markBlock));
	if (input.before) blocks.unshift({ kind: "before", key: "before" });
	if (input.after) blocks.push({ kind: "after", key: "after" });

	const plan = items.find((i) => i.kind === "plan");
	let at: TurnView["plan"];
	if (plan?.kind === "plan" && plan.items.length && !isSettled(phase)) {
		const active = plan.items.findIndex((p) => p.status === "active");
		const done = plan.items.filter((p) => p.status === "done").length;
		const i = active >= 0 ? active : Math.min(done, plan.items.length - 1);
		at = { at: i + 1, total: plan.items.length, text: plan.items[i]!.text };
	}
	let live = liveOf(turn && { ...turn, items: seen }, input, phase, o);
	// The card above the box says it.
	if (o.docked && live?.kind === "needs" && (live.what === "approval" || live.what === "question"))
		live = undefined;
	const changed = live ? filesOf(items.filter((i) => i.kind === "tool")) : [];
	if (live && changed.length) live = { ...live, files: totalOf(changed) };
	return {
		id: input.id,
		...(header ? { header } : {}),
		blocks,
		...(live ? { live } : {}),
		// A sub-agent cannot outlive its turn; background work may, and only its own end clears it.
		running: items.filter(
			(i): i is ChildItem =>
				i.kind === "child" && alive(i) && (!isSettled(phase) || i.childKind === "background"),
		),
		...(at ? { plan: at } : {}),
	};
}
