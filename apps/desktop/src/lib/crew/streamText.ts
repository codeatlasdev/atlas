/**
 * Owns: the reply of a running task as hostd writes it (`crew_text`, `crew_text_since`, R12 #709) as the desktop reads
 * it: parsing a chunk and growing a document from chunks that may repeat, overlap or skip. Pure (no Svelte, no Tauri):
 * the contract tests feed it the fixtures hostd's own serializer wrote.
 *
 * A chunk is placed by `(message_id, offset)`, `offset` counting Unicode scalar values (`[...s]`) of the text already
 * sent for that message. A chunk at the held length appends, one below it trims the overlap, one above it is a hole the
 * caller reads back with `crew_text_since`. Text is a live view: when the task settles the task's reply replaces it.
 */

/** The capability a crew server reports in `info.caps` when it pushes `crew_text` and answers `crew_text_since`. */
export const STREAM_CAP = "crew_stream";

export function hasStream(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(STREAM_CAP);
}

/** One `crew_text` push. */
export interface TextChunk {
	crewmate_id: string;
	task_id: string;
	message_id: string;
	/** Characters of the message sent before this chunk. */
	offset: number;
	text: string;
	/** The newest `crew_run` number when it was written: the order against the numbered events. */
	after_seq: number;
	/** The message is complete. */
	end: boolean;
	/** The message outgrew what hostd streams; the settled reply has the rest. */
	truncated: boolean;
}

/** One message of a task's reply as far as it was heard. */
export interface TextMessage {
	id: string;
	text: string;
	/** Characters of `text`: what the next chunk's `offset` is. */
	chars: number;
	ended: boolean;
	truncated: boolean;
	/**
	 * The newest `crew_run` number when the message began: it stands after the events up to that number. Absent for a
	 * message only read back with `crew_text_since`, which does not say (it is then placed after what is known).
	 */
	afterSeq?: number;
}

/** What the desktop holds of one running task's reply. */
export interface TaskText {
	messages: TextMessage[];
}

const asString = (v: unknown): string | null => (typeof v === "string" ? v : null);
const asNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

/** A `crew_text` push, or `null` when it is not one: never throws on what a newer hostd sends. */
export function parseTextChunk(raw: unknown): TextChunk | null {
	const o = raw as Record<string, unknown> | null;
	if (!o || typeof o !== "object") return null;
	const task = asString(o.task_id);
	const message = asString(o.message_id);
	const offset = asNum(o.offset);
	const text = asString(o.text);
	if (task === null || message === null || offset === null || text === null) return null;
	return {
		crewmate_id: asString(o.crewmate_id) ?? "",
		task_id: task,
		message_id: message,
		offset,
		text,
		after_seq: asNum(o.after_seq) ?? 0,
		end: o.end === true,
		truncated: o.truncated === true,
	};
}

const chars = (s: string): number => {
	let n = 0;
	for (const _ of s) n++;
	return n;
};

/** `s` without its first `n` characters. */
const skip = (s: string, n: number): string => Array.from(s).slice(n).join("");

/**
 * Apply `chunk` to a task's text. `gap`: the chunk starts after what is held (a push was lost, or the client opened while
 * the reply was being written): the state is left as it was and the caller reads `crew_text_since` from
 * `(chunk.message_id, held characters)`. A chunk already held changes nothing and returns the same state.
 */
export function applyChunk(state: TaskText | undefined, chunk: TextChunk): { state: TaskText; gap: boolean } {
	const s = state ?? { messages: [] };
	const i = s.messages.findIndex((m) => m.id === chunk.message_id);
	if (i < 0) {
		if (chunk.offset !== 0) return { state: s, gap: true };
		const m: TextMessage = {
			id: chunk.message_id,
			text: chunk.text,
			chars: chars(chunk.text),
			ended: chunk.end,
			truncated: chunk.truncated,
			...(chunk.after_seq > 0 ? { afterSeq: chunk.after_seq } : {}),
		};
		return { state: { messages: [...s.messages, m] }, gap: false };
	}
	const held = s.messages[i];
	if (chunk.offset > held.chars) return { state: s, gap: true };
	const fresh = chunk.offset < held.chars ? skip(chunk.text, held.chars - chunk.offset) : chunk.text;
	const ended = held.ended || chunk.end;
	const truncated = held.truncated || chunk.truncated;
	if (fresh === "" && ended === held.ended && truncated === held.truncated) return { state: s, gap: false };
	const next: TextMessage = {
		...held,
		text: held.text + fresh,
		chars: held.chars + chars(fresh),
		ended,
		truncated,
	};
	return { state: { messages: s.messages.map((m, j) => (j === i ? next : m)) }, gap: false };
}

/** The `crew_text_since` reply. */
export interface TextSince {
	messages: { message_id: string; start: number; text: string; ended: boolean; truncated: boolean }[];
	settled: boolean;
	more: boolean;
}

/** The reply as a typed value, or `null` when it is not one. */
export function parseTextSince(raw: unknown): TextSince | null {
	const o = raw as Record<string, unknown> | null;
	if (!o || !Array.isArray(o.messages)) return null;
	const messages: TextSince["messages"] = [];
	for (const m of o.messages as Record<string, unknown>[]) {
		const id = asString(m?.message_id);
		const text = asString(m?.text);
		const start = asNum(m?.start);
		if (id === null || text === null || start === null) return null;
		messages.push({ message_id: id, start, text, ended: m.ended === true, truncated: m.truncated === true });
	}
	return { messages, settled: o.settled === true, more: o.more === true };
}

/**
 * The state after a `crew_text_since` reply: each message applied as a chunk at its `start`. A settled task has no text
 * of its own any more (the task holds the reply), so `undefined`. A message that starts after what is held and that
 * the state has never seen cannot be placed: it is left out (the next reply names it from 0).
 */
export function applySince(state: TaskText | undefined, reply: TextSince): TaskText | undefined {
	if (reply.settled) return undefined;
	let s = state;
	for (const m of reply.messages) {
		s = applyChunk(s, {
			crewmate_id: "",
			task_id: "",
			message_id: m.message_id,
			offset: m.start,
			text: m.text,
			after_seq: 0,
			end: m.ended,
			truncated: m.truncated,
		}).state;
	}
	return s;
}

const ACTION_LINE = "ATLAS_ACTION:";

/**
 * `text` as a person reads it: without the `ATLAS_ACTION: {...}` line an agent ends a reply with to ask for a card (it
 * is for Atlas; the card is the part shown). hostd strips it from the settled reply, but the text streamed while the
 * reply was written has it, and a task cancelled at its card keeps that text. A last line still being written (`ATLA`,
 * `ATLAS_ACTION: {"ki`) is hidden too, so the line never flashes while it arrives.
 */
export function withoutAction(text: string): string {
	if (!text.includes("ATLA")) return text;
	const lines = text.split("\n");
	const kept = lines.filter((l, i) => {
		const t = l.trimStart();
		if (t.startsWith(ACTION_LINE)) return false;
		return !(i === lines.length - 1 && t.length >= 4 && ACTION_LINE.startsWith(t));
	});
	return kept.length === lines.length ? text : kept.join("\n").trimEnd();
}

/** The messages of the reply heard so far that have any text to show, oldest first; `chars` stays what was received. */
export function heardMessages(state: TaskText | undefined): TextMessage[] {
	return (state?.messages ?? [])
		.map((m) => {
			const text = withoutAction(m.text);
			return text === m.text ? m : { ...m, text };
		})
		.filter((m) => m.text !== "");
}

/** Where to read from when a chunk left a hole: the message and how many characters of it are held. */
export function resumePoint(
	state: TaskText | undefined,
	messageId: string,
): { message: string; offset: number } {
	const held = state?.messages.find((m) => m.id === messageId);
	return { message: messageId, offset: held?.chars ?? 0 };
}
