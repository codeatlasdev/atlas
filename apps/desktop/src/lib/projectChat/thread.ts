/**
 * Owns: what a conversation's events say: the turns, the cards that wait, the queue and hostd's word on each message.
 * No command and no storage: `Conversation` does those.
 */
import { applyChunk, applyLine, emptyThread, type Thread } from "#lib/chat/model.ts";
import type { TurnData } from "#lib/chat/rows.ts";
import type { Queued } from "#lib/chat/queue.ts";
import type { Question, Sent, TurnInput } from "#lib/chat/view.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { fromOf, parseChunk, parseLine, type PictureRef } from "#lib/chat/wire.ts";
import type { WireImage, WireMessage } from "./outbox.ts";

export interface Capabilities {
	steer?: boolean;
	models?: boolean;
	effort?: boolean;
	modes?: boolean;
	images?: boolean;
	terminal?: boolean;
	/** A question is answered beside the turn. */
	aside?: boolean;
	/** How words reach a helper. An older hostd does not say: through the main agent. */
	helpers?: "direct" | "relay";
}

export interface Options {
	models?: { id: string; label: string; efforts?: string[] }[];
	efforts?: string[];
	modes?: string[];
	model?: string | null;
	effort?: string | null;
	mode?: string | null;
	signed_in?: boolean;
	/** Another one when the engine's commands changed (`chat_commands`). */
	menu?: string;
}

export interface AskQuestion {
	id: string;
	question: string;
	header?: string;
	multi?: boolean;
	options?: { label: string; description?: string }[];
}

/** A card that waits, as hostd shows it (`ask` on the line, `asks` in the view). */
export interface Ask {
	id: string;
	kind: "approval" | "question";
	tool: string;
	title?: string;
	input?: unknown;
	always?: boolean;
	/** The rules an "always" allows, in the engine's spelling. */
	rules?: string[];
	/** The call that waits, when the engine names it. */
	call_id?: string;
	/** The engine takes a message with a denial. A hostd that does not say so would drop it. */
	takes_reason?: boolean;
	/** The text of a plan to be approved, when the input does not hold it. */
	plan?: string;
	/** `plan` is only its beginning: the file holds the rest. */
	plan_partial?: boolean;
	plan_file?: string;
	questions?: AskQuestion[];
	html?: string;
}

/** What a place says in words; the app passes its catalog, tests pass keys. */
export interface Words {
	/** An error of a command, in the app's language. */
	error: (e: unknown) => string;
	/** hostd could not be reached (the read-only copy is shown). */
	offline: (e: unknown) => boolean;
	turnFailed: (why: string | undefined, agent: string) => string;
	trustFirst: () => string;
}

export type Raw = Record<string, unknown>;
type Line = NonNullable<ReturnType<typeof parseLine>>;

export const settled = (p: unknown) => p === "done" || p === "failed" || p === "cancelled";

const pictureOf = (raw: unknown, turn: string): PictureRef | undefined => {
	const e = parseLine({
		turn,
		seq: 1,
		event: { ...(raw as Raw), type: "picture" },
	})?.event;
	return e?.type === "picture" ? e.picture : undefined;
};

const pictured = (raw: unknown, turn: string): PictureRef[] =>
	(Array.isArray(raw) ? raw : []).flatMap((one) => pictureOf(one, turn) ?? []);

/** Each mode once (what is shown is keyed by it), the current one among them: claude calls `manual` "default". */
export const listed = (o: Options): Options => ({
	...o,
	...(o.modes ? { modes: dedupeBy(o.mode ? [o.mode, ...o.modes] : o.modes, (x) => x) } : {}),
});

export abstract class ConversationThread {
	agent = "";
	cwd = "";
	options: Options = {};
	queue: Queued[] = [];
	paused = false;
	/** The turn that runs, if any. */
	running: string | undefined;
	context: { used: number; max: number } | undefined;
	/** The cards that wait, by request id. */
	readonly asks = new Map<string, Ask>();

	protected thread: Thread = emptyThread();
	protected inputs = new Map<string, TurnInput>();
	protected cursor = { gen: 0, seq: 0 };
	/** The lines applied, for the offline copy. */
	protected lines: Raw[] = [];
	/** The question of a card that is being answered, and what was answered so far. */
	protected answers = new Map<string, Record<string, string[]>>();
	/** hostd said it cannot know whether the engine took these: the same id would not send them again. */
	protected unconfirmed = new Set<string>();
	/** The pictures of the queued messages, by client id. */
	protected queuedImages = new Map<string, WireImage[]>();
	/** Words for a helper that its model has not had: what became of them changes their line. */
	#unheard = new Map<string, { turn: string; event: Line["event"] }>();
	#order: string[] = [];
	/** Lines applied per turn: the fold numbers a turn's own lines, the wire numbers the conversation's. */
	#local = new Map<string, number>();
	/** Every question card a turn asked, in order, and the turn of every card that waits. */
	#asked = new Map<string, { id: string; question: Question }[]>();
	#askTurn = new Map<string, string>();

	constructor(protected words: Words) {}

	/** hostd shows this message now. */
	protected abstract taken(id: string): void;
	/** A piece of a message's live text did not arrive. */
	protected abstract lost(message: string, after: number): void;

	/** Numbered anew: what was read is read again. */
	protected reset(gen: number) {
		this.thread = emptyThread();
		this.#local.clear();
		this.lines = [];
		this.#order = [];
		this.inputs.clear();
		this.#asked.clear();
		this.#askTurn.clear();
		this.#unheard.clear();
		this.cursor = { gen, seq: 0 };
	}

	/** The turns in the order they were first heard of. */
	protected rows(): TurnData[] {
		const by = new Map(this.thread.turns.map((t) => [t.id, t]));
		return this.#order.map((id) => ({
			input: this.inputs.get(id)!,
			turn: by.get(id),
		}));
	}

	protected get heard(): boolean {
		return this.#order.length > 0;
	}

	/** One `chat_run` or `chat_text` line. */
	protected apply(o: Raw) {
		if (o.ev === "chat_text") return this.#text(o);
		// A word about the conversation itself (the queue, another engine) names no turn: it stands with the newest.
		const at = o.turn || this.#order.at(-1) || "";
		const line = parseLine({ ...o, turn: at || "conversation" });
		if (o.ev !== "chat_run" || !line) return;
		if (line.seq <= this.cursor.seq) return;
		this.cursor.seq = line.seq;
		this.lines.push(o);

		const event = o.event as Raw;
		if (event.type === "notice" && this.#notice(o, line)) return;
		const prompt = o.prompt as
			| {
					client_id: string;
					text: string;
					steer?: boolean;
					parent?: string;
					held?: boolean;
					from?: unknown;
			  }
			| undefined;
		// Words said to a helper stand in the turn that started it, whichever turn runs now.
		if (prompt?.parent) {
			const by = this.thread.turns.find((t) =>
				t.items.some((i) => i.kind === "child" && i.id === prompt.parent),
			);
			if (by) line.turn = by.id;
		}
		if (line.event.type === "child" && typeof o.chat === "string") line.event.chat = o.chat;
		// The end of a background job stands where it started, whichever turn runs now.
		if (line.event.type === "child" && line.event.kind === "background") {
			const { id } = line.event;
			const by = this.thread.turns.find((t) => t.items.some((i) => i.kind === "child" && i.id === id));
			if (by) line.turn = by.id;
		}
		const turn = line.turn;
		if (prompt) {
			this.taken(prompt.client_id);
			if (prompt.steer) {
				const images = pictured(o.pictures, turn);
				const to = prompt.parent ? { parent: prompt.parent } : {};
				const from = fromOf(prompt.from);
				line.event = {
					type: "said",
					id: prompt.client_id,
					text: prompt.text,
					images,
					...to,
					...(from ? { from } : {}),
				};
				if (prompt.held) {
					this.#unheard.set(prompt.client_id, { turn, event: line.event });
					line.event = { ...line.event, state: "queued" };
				}
			} else this.#prompt(turn, prompt, o.pictures, line.ts);
			if (o.terminal) this.patch(turn, { terminal: true });
		}
		if (o.ask) this.#held(o.ask as Ask, line);
		if (event.type === "approval_resolved") this.#resolved(o, line);
		if (event.type === "phase") this.#phase(event, line);
		if (event.type === "context") this.context = { used: event.used as number, max: event.max as number };

		// Nothing was said yet: there is no thread to stand in.
		if (!at) return;
		const seq = (this.#local.get(turn) ?? 0) + 1;
		this.#local.set(turn, seq);
		this.know(turn);
		this.thread = applyLine(this.thread, { ...line, seq, gen: 0 }).thread;
	}

	#text(o: Raw) {
		const chunk = parseChunk(o);
		if (!chunk) return;
		const after = this.#local.get(chunk.turn) ?? 0;
		const grown = applyChunk(this.thread, { ...chunk, after_seq: after });
		this.thread = grown.thread;
		if (grown.gap) this.lost(chunk.message_id, Number(o.after_seq) || 0);
	}

	/** `true`: the notice is about the conversation, not a line of a turn. */
	#notice(o: Raw, line: Line): boolean {
		const { code, params = {} } = o.event as {
			code: string;
			params?: Record<string, string>;
		};
		const told = code === "message" ? this.#unheard.get(params.id!) : undefined;
		if (told) {
			this.#unheard.delete(params.id!);
			line.turn = told.turn;
			line.event =
				params.state === "read" ? told.event : ({ ...told.event, state: "unknown" } as Line["event"]);
			return false;
		}
		if (code === "message") this.said(params.id!, params.state!);
		else if (code === "queue") this.applyQueue(o.queue as Parameters<typeof this.applyQueue>[0]);
		else if (code === "options") this.options = listed(o.options as Options);
		else if (code === "session_restarted") this.patch(line.turn, { cut: true });
		else if (code === "turn_failed")
			this.patch(line.turn, {
				error: {
					title: this.words.turnFailed(params.why, this.agent),
					detail: params.why ?? "",
				},
			});
		else {
			if (code === "engine_switched") {
				this.agent = params.to!;
				line.event = {
					type: "notice",
					code: "engine_switched",
					params: {
						engine: params.to!,
						...(Number(params.dropped) > 0 ? { lost: params.dropped! } : {}),
					},
				};
			}
			return false;
		}
		return true;
	}

	/** A card that waits for the person. A question is the turn's input, not an event of its thread. */
	#held(ask: Ask, line: Line) {
		this.asks.set(ask.id, ask);
		this.#askTurn.set(ask.id, line.turn);
		if (ask.kind !== "question") return;
		const cards = this.#asked.get(line.turn) ?? [];
		if (!cards.some((c) => c.id === ask.id))
			this.#asked.set(line.turn, [...cards, { id: ask.id, question: this.#question(ask) }]);
		this.#questions(line.turn);
		line.event = { type: "unknown" };
	}

	#resolved(o: Raw, line: Line) {
		const req = (o.event as Raw).req as string;
		const held = this.asks.get(req);
		this.asks.delete(req);
		this.#askTurn.delete(req);
		const card = this.#asked.get(line.turn)?.find((c) => c.id === req);
		if (held?.kind !== "question" && !card) return;
		// The record says what was answered; this window's own memory covers a hostd that does not.
		const answers = (o.answers ?? this.answers.get(req) ?? {}) as Record<string, string | string[]>;
		const said = Object.values(answers).flat();
		this.answers.delete(req);
		const asked = held ? questionsOf(held) : [];
		const each =
			asked.length > 1
				? asked.flatMap((q) =>
						answers[q.id] === undefined
							? []
							: {
									question: q.question,
									text: [answers[q.id]!].flat().join(", "),
								},
					)
				: [];
		if (card && said.length)
			card.question = {
				...card.question,
				answer: {
					text: said.join(", "),
					...(typeof o.by === "string" ? { by: o.by } : {}),
					...(each.length ? { each } : {}),
				},
			};
		this.#questions(line.turn);
		line.event = { type: "unknown" };
	}

	#phase(event: Raw, line: Line) {
		const turn = line.turn;
		if (event.phase === "running") this.running = turn;
		if (!settled(event.phase)) return this.patch(turn, { stage: undefined });
		if (this.running === turn) this.running = undefined;
		this.#close(turn);
		this.patch(turn, { stopping: false, stage: undefined });
	}

	/** hostd no longer has this card. */
	protected gone(req: string) {
		const turn = this.#askTurn.get(req);
		this.asks.delete(req);
		this.#askTurn.delete(req);
		this.answers.delete(req);
		if (turn) this.#questions(turn);
	}

	/** `steering`: those the running turn was given. An older hostd does not say. */
	protected applyQueue(q: { items: WireMessage[]; paused: boolean; steering?: string[] }) {
		this.queue = dedupeBy(q.items, (m) => m.client_id).map((m) => ({
			id: m.client_id,
			text: m.text,
			...(m.from ? { from: fromOf(m.from)! } : {}),
			...(q.steering?.includes(m.client_id) ? { going: "turn" as const } : {}),
		}));
		this.queuedImages = new Map(q.items.map((m) => [m.client_id, m.images ?? []]));
		for (const m of q.items) this.taken(m.client_id);
		this.paused = q.paused;
	}

	#prompt(
		turn: string,
		{ text, from: raw }: { text: string; from?: unknown },
		pictures: unknown,
		at: number,
	) {
		const from = fromOf(raw);
		const images = pictured(pictures, turn);
		const held = this.inputs.get(turn)?.sent;
		const state = held?.state === "queued" || held?.state === "sending" ? undefined : held?.state;
		this.patch(turn, {
			trust: undefined,
			phase: undefined,
			error: undefined,
			sent: {
				text,
				at,
				receipt: "sent",
				...(from ? { from } : {}),
				...(images.length ? { images } : held?.images ? { images: held.images } : {}),
				...(state ? { state } : {}),
			},
		});
	}

	/** A turn that is over asks nothing: its cards are gone with it. */
	#close(turn: string) {
		for (const [id, of] of this.#askTurn) {
			if (of !== turn) continue;
			this.asks.delete(id);
			this.#askTurn.delete(id);
			this.answers.delete(id);
		}
		if (this.#asked.has(turn)) this.#questions(turn);
	}

	/** The turn's question cards as the view reads them: all of them, and the one that is open or was answered last. */
	#questions(turn: string) {
		const cards = this.#asked.get(turn) ?? [];
		const open = cards.find((c) => this.asks.has(c.id));
		const ask = open?.question ?? cards.findLast((c) => c.question.answer)?.question;
		const questions = cards.map((c) => c.question);
		this.patch(turn, {
			ask,
			questions: questions.length ? questions : undefined,
		});
	}

	/** hostd's word on a message. `unknown` under a turn that already did something is not said: it was read. */
	protected said(id: string, state: string) {
		// An id hostd has a word on is an id it holds.
		this.taken(id);
		const held = this.inputs.get(id)?.sent;
		if (!held) return;
		const answered = this.thread.turns.some((t) => t.id === id && t.items.length > 0);
		if (state === "unknown") this.unconfirmed.add(id);
		const next: Sent["state"] =
			state === "not_sent" ? "failed" : state === "unknown" && !answered ? "unknown" : undefined;
		const { state: _, ...sent } = state === "read" ? { ...held, receipt: "got" as const } : held;
		this.patch(id, { sent: next ? { ...sent, state: next } : sent });
	}

	#question(ask: Ask): Question {
		const q = questionsOf(ask)[0];
		return {
			question: q?.question ?? ask.title ?? ask.tool,
			...(q?.multi ? { multi: true } : {}),
			options: (q?.options ?? []).map((o) => ({
				key: o.label,
				title: o.label,
				...(o.description ? { detail: o.description } : {}),
			})),
		};
	}

	protected know(turn: string) {
		if (!this.inputs.has(turn)) this.inputs.set(turn, { id: turn });
		if (!this.#order.includes(turn)) this.#order.push(turn);
	}

	protected patch(turn: string, patch: { [K in keyof TurnInput]?: TurnInput[K] | undefined }) {
		this.know(turn);
		const next = { ...this.inputs.get(turn)!, ...patch } as TurnInput;
		for (const k of Object.keys(patch) as (keyof TurnInput)[]) if (patch[k] === undefined) delete next[k];
		this.inputs.set(turn, next);
	}
}

/** The questions of a card; an engine's HTML form is read into one per control, never drawn as HTML. */
export function questionsOf(ask: Ask): AskQuestion[] {
	if (ask.questions) return ask.questions;
	if (!ask.html || typeof DOMParser === "undefined") return [];
	// An inert document: nothing of it runs or loads.
	const doc = new DOMParser().parseFromString(ask.html, "text/html");
	const by = new Map<string, AskQuestion>();
	for (const el of doc.querySelectorAll<HTMLInputElement>("input[name], select[name], textarea[name]")) {
		if (el.type === "hidden") continue;
		// A choice's label names the choice; what is asked is its group's legend.
		const choice = el.type === "radio" || el.type === "checkbox";
		const asked = choice ? el.closest("fieldset")?.querySelector("legend") : el.closest("label");
		const q = by.get(el.name) ?? {
			id: el.name,
			question: asked?.textContent?.trim() || el.name,
			options: [],
		};
		by.set(el.name, q);
		if (choice) q.options!.push({ label: el.value });
		for (const o of el.querySelectorAll("option")) q.options!.push({ label: o.value });
	}
	return [...by.values()];
}
