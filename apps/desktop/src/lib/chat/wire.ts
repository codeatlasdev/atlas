/**
 * Owns: the events of a conversation as they arrive (`crew_run` and `chat_run` carry the same `event`), read into
 * types. Pure. A line this build does not know is kept as `unknown` so that its number still counts; a malformed one is
 * `null`. Names are those of hostd's serializer (`crew/run_events.rs`, contract §2).
 */
import { parseTextChunk, type TextChunk } from "#lib/crew/streamText.ts";

export type Phase = "queued" | "running" | "waiting" | "done" | "failed" | "cancelled" | "unknown";
export type WaitOn = "call" | "question" | "child" | "card";
export type PlanStatus = "pending" | "active" | "done";
export interface PlanItem {
	text: string;
	status: PlanStatus;
}
export type FileOp = "added" | "edited" | "deleted" | "renamed";
export interface FileDelta {
	path: string;
	op: FileOp;
	added?: number;
	removed?: number;
}
/** A picture of the conversation: the bytes are a file beside the record, asked for by `hash` or `name`, never inline. */
export interface PictureRef {
	hash: string;
	/** The attachment's name, when the place fetches by it. */
	name?: string;
	mime: string;
	width?: number;
	height?: number;
	bytes: number;
	/** `read`, `tool`, `browser`, `simulator`, `screen`, `app`, `made`, `person`. */
	origin: string;
	alt?: string;
	/** What it is a picture of (URL, file, device): two of the same target compare before and after. */
	target?: string;
	/** Why there are no bytes. */
	state?: "too_big" | "failed" | "removed" | "denied";
}
/**
 * Whose words reached a chat when they are not the person's (`from` on a prompt, a `said` and a queued message). `mail`
 * and `reply_to` are ids of the messages between agents.
 */
export interface From {
	kind: "agent" | "parent" | "crewmate";
	name: string;
	engine?: string;
	mail?: string;
	reply_to?: string;
	/** It asks for an answer. */
	ask?: boolean;
}

/** A call's input and output: the person's own project only; never on the crew wire. */
export interface Detail {
	input?: Record<string, unknown>;
	output?: string;
}
export type ChildKind = "subagent" | "delegation" | "background";
export type ChildState = "running" | "waiting" | "done" | "failed" | "cancelled" | "unknown";

export type Event =
	| {
			type: "tool_started";
			callId: string;
			tool: string;
			summary?: string;
			parent?: string;
			detail?: Detail;
			verb?: string;
			object?: string;
	  }
	| {
			type: "tool_ended";
			callId: string;
			tool: string;
			/** `null`: the engine did not say how it ended. */
			ok: boolean | null;
			ms?: number;
			summary?: string;
			parent?: string;
			files: FileDelta[];
			detail?: Detail;
			pictures?: PictureRef[];
	  }
	| { type: "picture"; picture: PictureRef; callId?: string; parent?: string }
	| { type: "approval_held"; req: string; tool: string; expiresAt: number; rule?: string; callId?: string }
	| { type: "approval_resolved"; req: string; decision: string; source: string; by?: string; reason?: string }
	| { type: "phase"; phase: Phase; on?: WaitOn }
	/** The person's words into the running turn, once the engine has them. Made by a place, not on the wire. */
	/** `state`: words for a helper that its model has not had yet, or nobody knows. */
	| {
			type: "said";
			id: string;
			text: string;
			images: PictureRef[];
			state?: "queued" | "unknown";
			from?: From;
	  }
	| { type: "text"; text: string }
	| { type: "plan"; items: PlanItem[] }
	| { type: "stalled"; secs: number }
	| { type: "retrying"; why: string; attempt: number; max: number; delayMs: number; resetsAt?: number }
	| { type: "message"; id: string; text: string; truncated: boolean; last: boolean; parent?: string }
	| { type: "reasoning"; id: string; done: boolean; ms?: number }
	| {
			type: "child";
			id: string;
			parent?: string;
			kind: ChildKind;
			name: string;
			title?: string;
			/** The whole task it was given. */
			brief?: string;
			agent?: string;
			/** A delegation: whose task it is, to open its own run. */
			task?: { crewmate: string; task: string };
			/** A helper of any engine that is a conversation of its own: the one to open. */
			chat?: string;
			state: ChildState;
			result?: string;
	  }
	| { type: "notice"; code: string; params: Record<string, string> }
	| { type: "context"; used: number; max: number }
	| { type: "unknown" };

export interface Line {
	/** The turn it belongs to: the crew task, or the project chat's turn. */
	turn: string;
	seq: number;
	/** The numbering `seq` is in: a higher one starts the turn over (hostd restarted with a full events file). */
	gen: number;
	/** Milliseconds. */
	ts: number;
	event: Event;
	/** Brought from a terminal or another session: its times are not the turn's. */
	untimed?: true;
}

type Raw = Record<string, unknown>;
const obj = (v: unknown): Raw | null => (v && typeof v === "object" && !Array.isArray(v) ? (v as Raw) : null);
const str = (v: unknown): string => (typeof v === "string" ? v : "");
const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
const one = <T extends string>(v: unknown, of: readonly T[], or: T): T =>
	of.includes(v as T) ? (v as T) : or;
/** Keeps only the keys that have a value, so an optional stays absent. */
const some = <K extends string, V>(key: K, v: V | undefined | null | "") =>
	(v === undefined || v === null || v === "" ? {} : { [key]: v }) as { [P in K]?: V };

const PHASES: readonly Phase[] = ["queued", "running", "waiting", "done", "failed", "cancelled", "unknown"];
const WAITS: readonly WaitOn[] = ["call", "question", "child", "card"];

function files(v: unknown): FileDelta[] {
	if (!Array.isArray(v)) return [];
	const out: FileDelta[] = [];
	for (const raw of v) {
		const f = obj(raw);
		if (!f || !str(f.path)) continue;
		out.push({
			path: str(f.path),
			op: one(f.op, ["added", "edited", "deleted", "renamed"], "edited"),
			...some("added", num(f.added)),
			...some("removed", num(f.removed)),
		});
	}
	return out;
}

function plan(v: unknown): PlanItem[] {
	if (!Array.isArray(v)) return [];
	const out: PlanItem[] = [];
	for (const raw of v) {
		const text = str(obj(raw)?.text).trim();
		if (text) out.push({ text, status: one((raw as Raw).status, ["pending", "active", "done"], "pending") });
	}
	return out;
}

function pictureRef(v: unknown): PictureRef | undefined {
	const p = obj(v);
	if (!p || !str(p.hash)) return undefined;
	const state = one(p.state, ["ready", "too_big", "failed", "removed", "denied"], "ready");
	return {
		hash: str(p.hash),
		...some("name", str(p.name)),
		mime: str(p.mime) || str(p.media),
		...some("width", num(p.width)),
		...some("height", num(p.height)),
		bytes: num(p.bytes) ?? 0,
		origin: str(p.origin),
		...some("alt", str(p.alt)),
		...some("target", str(p.target)),
		...(state === "ready" ? {} : { state }),
	};
}

const pictureRefs = (v: unknown): PictureRef[] | undefined => {
	if (!Array.isArray(v)) return undefined;
	const out = v.map(pictureRef).filter((p) => p !== undefined);
	return out.length ? out : undefined;
};

export function fromOf(v: unknown): From | undefined {
	const f = obj(v);
	if (!f || !str(f.name)) return undefined;
	return {
		kind: one(f.kind, ["agent", "parent", "crewmate"], "agent"),
		name: str(f.name),
		...some("engine", str(f.engine)),
		...some("mail", str(f.mail)),
		// An answer whose question is not known is still an answer.
		...(typeof f.reply_to === "string" ? { reply_to: f.reply_to } : {}),
		...(f.ask === true ? { ask: true } : {}),
	};
}

function detailOf(v: unknown): Detail | undefined {
	const d = obj(v);
	const input = obj(d?.input);
	const output = str(d?.output);
	if (!input && !output) return undefined;
	return { ...some("input", input), ...some("output", output) };
}

function toolEvent(e: Raw): Event {
	if (e.type === "tool_started")
		return {
			type: "tool_started",
			callId: str(e.call_id),
			tool: str(e.tool),
			...some("summary", str(e.summary)),
			...some("parent", str(e.parent)),
			...some("detail", detailOf(e.detail)),
			...some("verb", str(e.verb)),
			...some("object", str(e.object)),
		};
	return {
		type: "tool_ended",
		callId: str(e.call_id),
		tool: str(e.tool),
		ok: typeof e.ok === "boolean" ? e.ok : null,
		...some("ms", num(e.duration_ms)),
		...some("summary", str(e.summary)),
		...some("parent", str(e.parent)),
		files: files(e.files),
		...some("detail", detailOf(e.detail)),
		...some("pictures", pictureRefs(e.pictures)),
	};
}

function childEvent(e: Raw): Event {
	const task = obj(e.task);
	// hostd says `{crewmate_id, task_id}`; absent for an engine's own subagent.
	return {
		type: "child",
		id: str(e.id),
		...some("parent", str(e.parent)),
		kind: one(e.kind, ["subagent", "delegation", "background"], "subagent"),
		name: str(e.name),
		...some("title", str(e.title)),
		...some("brief", str(e.brief)),
		...some("agent", str(e.agent)),
		...some("task", task ? { crewmate: str(task.crewmate_id), task: str(task.task_id) } : undefined),
		state: one(e.state, ["running", "waiting", "done", "failed", "cancelled", "unknown"], "unknown"),
		...some("result", str(e.result)),
	};
}

/** A held call. The project chat sends the card beside it: `ask`, with the rules an "always" would allow. */
function heldEvent(e: Raw): Event {
	const ask = obj(e.ask);
	const rules = ask?.always === true && Array.isArray(ask.rules) ? ask.rules.map(String).join(", ") : "";
	return {
		type: "approval_held",
		req: str(ask?.id) || str(e.req),
		tool: str(e.tool) || str(ask?.tool),
		expiresAt: (num(e.expires_at) ?? 0) * 1000,
		...some("rule", rules || str(e.rule)),
		...some("callId", str(ask?.call_id)),
	};
}

function saidEvent(e: Raw): Event {
	return {
		type: "said",
		id: str(e.id),
		text: str(e.text),
		images: pictureRefs(e.images) ?? [],
		...some("state", e.state === "queued" || e.state === "unknown" ? e.state : undefined),
		...some("from", fromOf(e.from)),
	};
}

function parseEvent(e: Raw): Event {
	switch (e.type) {
		case "tool_started":
		case "tool_ended":
			return toolEvent(e);
		case "approval_held":
			return heldEvent(e);
		case "approval_resolved":
			return {
				type: e.type,
				req: str(e.req),
				decision: str(e.decision),
				source: str(e.source),
				...some("by", str(e.by) || undefined),
				...some("reason", str(e.reason) || undefined),
			};
		case "phase":
			return {
				type: e.type,
				phase: one(e.phase, PHASES, "unknown"),
				...some("on", WAITS.includes(e.on as WaitOn) ? (e.on as WaitOn) : undefined),
			};
		case "text":
			return { type: e.type, text: str(e.text) };
		case "said":
			return saidEvent(e);
		case "plan":
			return { type: e.type, items: plan(e.items) };
		case "stalled":
			return { type: e.type, secs: num(e.secs) ?? 0 };
		case "retrying": {
			const resets = num(e.resets_at);
			return {
				type: e.type,
				why: str(e.why),
				attempt: num(e.attempt) ?? 0,
				max: num(e.max) ?? 0,
				delayMs: num(e.delay_ms) ?? 0,
				...some("resetsAt", resets === undefined ? undefined : resets * 1000),
			};
		}
		case "message":
			return {
				type: e.type,
				id: str(e.id),
				text: str(e.text),
				truncated: e.truncated === true,
				last: e.last === true,
				...some("parent", str(e.parent)),
			};
		case "reasoning":
			return { type: e.type, id: str(e.id), done: e.done === true, ...some("ms", num(e.ms)) };
		case "child":
			return childEvent(e);
		case "picture": {
			const picture = pictureRef(e);
			if (!picture) return { type: "unknown" };
			return {
				type: "picture",
				picture,
				...some("callId", str(e.call_id)),
				...some("parent", str(e.parent)),
			};
		}
		case "notice":
			return {
				type: e.type,
				code: str(e.code),
				params: Object.fromEntries(Object.entries(obj(e.params) ?? {}).map(([k, x]) => [k, String(x)])),
			};
		case "context":
			return { type: e.type, used: num(e.used) ?? 0, max: num(e.max) ?? 0 };
		default:
			return { type: "unknown" };
	}
}

/** A `crew_text` or `chat_text` push: a piece of a message being written. */
export interface Chunk extends Omit<TextChunk, "task_id" | "crewmate_id"> {
	turn: string;
}

export function parseChunk(raw: unknown): Chunk | null {
	const o = obj(raw);
	const chunk = o && parseTextChunk({ ...o, task_id: str(o.task_id) || str(o.turn) });
	if (!chunk?.task_id) return null;
	const { task_id, crewmate_id: _crewmate, ...rest } = chunk;
	return { turn: task_id, ...rest };
}

/** A `chat_peek` push: the last lines of a running call, never stored. */
export interface Peek {
	turn: string;
	callId: string;
	lines: string[];
}

export function parsePeek(raw: unknown): Peek | null {
	const o = obj(raw);
	const turn = str(o?.turn) || str(o?.task_id);
	if (!o || !turn || !str(o.call_id) || !Array.isArray(o.lines)) return null;
	return { turn, callId: str(o.call_id), lines: o.lines.map(String).slice(-6) };
}

/** A `crew_run` or `chat_run` push (or one element of a replay). `ts` is in seconds on the wire. */
export function parseLine(raw: unknown): Line | null {
	const o = obj(raw);
	const event = obj(o?.event);
	const seq = num(o?.seq);
	const turn = str(o?.task_id) || str(o?.turn);
	if (!o || !event || seq === undefined || !turn) return null;
	// hostd may put a call's detail and pictures beside the event, on the line.
	const whole =
		o.detail || o.pictures || o.ask || o.by || o.reason
			? { detail: o.detail, pictures: o.pictures, ask: o.ask, by: o.by, reason: o.reason, ...event }
			: event;
	const untimed = o.terminal || o.import ? ({ untimed: true } as const) : {};
	return {
		turn,
		seq,
		gen: num(o.gen) ?? 0,
		ts: (num(o.ts) ?? 0) * 1000,
		event: parseEvent(whole),
		...untimed,
	};
}
