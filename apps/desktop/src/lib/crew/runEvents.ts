/**
 * Owns: the typed events of a task's run (`crew_run`, hostd's `crew::run_events`, N2 #696) as the desktop reads them:
 * parsing a line, folding the lines of a task into tool rows, and noticing a missed one. Pure (no Svelte, no Tauri):
 * the contract tests feed it the fixtures hostd's own serializer wrote.
 */

/** The capability a crew server reports in `info.caps` when it pushes run events and lists what needs a person. */
export const RUN_EVENTS_CAP = "crew_run_events";

export function hasRunEvents(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(RUN_EVENTS_CAP);
}

/** The phase of a task as hostd names it; `unknown` for one a newer hostd has and this build does not. */
export type RunPhase = "queued" | "running" | "waiting" | "done" | "failed" | "cancelled" | "unknown";

const PHASES = ["queued", "running", "waiting", "done", "failed", "cancelled"];

export type RunEvent =
	| { type: "tool_started"; call_id: string; tool: string; summary: string | null }
	| {
			type: "tool_ended";
			call_id: string;
			tool: string;
			ok: boolean | null;
			duration_ms: number | null;
			summary: string | null;
	  }
	| { type: "approval_held"; req: string; tool: string; expires_at: number }
	| { type: "approval_resolved"; req: string; decision: string; source: string }
	| { type: "phase"; phase: RunPhase }
	| { type: "text"; text: string }
	| { type: "unknown" };

/** One `crew_run` push (or one element of a `crew_run_since` reply), the clock in milliseconds. */
export interface RunLine {
	crewmate_id: string;
	task_id: string;
	seq: number;
	/** The numbering this line belongs to: 0 until a restart of hostd started it over (`gen` of the line, absent: 0). */
	gen: number;
	ts: number;
	event: RunEvent;
}

export type ToolStatus = "running" | "ok" | "failed";

/** A tool call as a row: `ok` is also a call whose engine did not say how it ended (hostd's `ok: null`). */
export interface ToolRow {
	callId: string;
	tool: string;
	summary?: string;
	status: ToolStatus;
	durationMs?: number;
	startedAt: number;
}

/** What the desktop knows of one task's run. */
export interface RunState {
	/** The newest sequence number applied; the next one hostd pushes is this plus one. */
	seq: number;
	/** The numbering `seq` is in (see {@link RunLine.gen}); a higher one on a line starts the task's run over. */
	gen: number;
	rows: ToolRow[];
	phase?: RunPhase;
	/** Held calls that wait for a person, by request id. */
	held: Record<string, { tool: string; expiresAt: number }>;
	/** The final reply, once the task settled. */
	text?: string;
	/** A `crew_run_since` reply was cut short: there are more events after `seq`. */
	more?: boolean;
}

const asString = (v: unknown): string | null => (typeof v === "string" ? v : null);
const asBool = (v: unknown): boolean | null => (typeof v === "boolean" ? v : null);
const asNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

function parseEvent(raw: Record<string, unknown>): RunEvent {
	switch (raw.type) {
		case "tool_started":
			return {
				type: "tool_started",
				call_id: asString(raw.call_id) ?? "",
				tool: asString(raw.tool) ?? "",
				summary: asString(raw.summary),
			};
		case "tool_ended":
			return {
				type: "tool_ended",
				call_id: asString(raw.call_id) ?? "",
				tool: asString(raw.tool) ?? "",
				ok: asBool(raw.ok),
				duration_ms: asNum(raw.duration_ms),
				summary: asString(raw.summary),
			};
		case "approval_held":
			return {
				type: "approval_held",
				req: asString(raw.req) ?? "",
				tool: asString(raw.tool) ?? "",
				expires_at: (asNum(raw.expires_at) ?? 0) * 1000,
			};
		case "approval_resolved":
			return {
				type: "approval_resolved",
				req: asString(raw.req) ?? "",
				decision: asString(raw.decision) ?? "",
				source: asString(raw.source) ?? "",
			};
		case "phase":
			return {
				type: "phase",
				phase: PHASES.includes(raw.phase as string) ? (raw.phase as RunPhase) : "unknown",
			};
		case "text":
			return { type: "text", text: asString(raw.text) ?? "" };
		default:
			return { type: "unknown" };
	}
}

/** A `crew_run` line, or `null` when it is not one (no task, no sequence): never throws on what a newer hostd sends. */
export function parseRunLine(raw: unknown): RunLine | null {
	const o = raw as Record<string, unknown> | null;
	if (!o || typeof o !== "object") return null;
	const seq = asNum(o.seq);
	const task = asString(o.task_id);
	const event = o.event;
	if (seq === null || task === null || !event || typeof event !== "object") return null;
	return {
		crewmate_id: asString(o.crewmate_id) ?? "",
		task_id: task,
		seq,
		gen: asNum(o.gen) ?? 0,
		ts: (asNum(o.ts) ?? 0) * 1000,
		event: parseEvent(event as Record<string, unknown>),
	};
}

const EMPTY: RunState = { seq: 0, gen: 0, rows: [], held: {} };

function fold(s: RunState, line: RunLine): RunState {
	const e = line.event;
	switch (e.type) {
		case "tool_started": {
			// The same id again while its row still runs is the same call; after it ended it is a new one (an engine that
			// numbers its calls per process reuses ids).
			if (s.rows.some((r) => r.callId === e.call_id && r.status === "running")) return s;
			const row: ToolRow = {
				callId: e.call_id,
				tool: e.tool,
				status: "running",
				startedAt: line.ts,
				...(e.summary ? { summary: e.summary } : {}),
			};
			return { ...s, rows: [...s.rows, row] };
		}
		case "tool_ended": {
			const status: ToolStatus = e.ok === false ? "failed" : "ok";
			const i = s.rows.findLastIndex((r) => r.callId === e.call_id && r.status === "running");
			const ended: Partial<ToolRow> = {
				status,
				...(e.duration_ms !== null ? { durationMs: e.duration_ms } : {}),
			};
			if (i < 0) {
				// Its start was not seen (a hook that only reports the end): a finished row.
				const row: ToolRow = {
					callId: e.call_id,
					tool: e.tool,
					startedAt: line.ts,
					...(e.summary ? { summary: e.summary } : {}),
					...ended,
				} as ToolRow;
				return { ...s, rows: [...s.rows, row] };
			}
			const rows = s.rows.slice();
			rows[i] = { ...rows[i], ...ended } as ToolRow;
			return { ...s, rows };
		}
		case "approval_held":
			return { ...s, held: { ...s.held, [e.req]: { tool: e.tool, expiresAt: e.expires_at } } };
		case "approval_resolved": {
			const { [e.req]: _gone, ...held } = s.held;
			return { ...s, held };
		}
		case "phase":
			return { ...s, phase: e.phase };
		case "text":
			return { ...s, text: e.text };
		case "unknown":
			return s;
	}
}

/**
 * Apply `line` to a task's state. `gap`: the line is not the next one (the client opened while the task ran, or a push
 * was lost): the state is left as it was and the caller reads `crew_run_since` from `state.seq`. A line already applied
 * changes nothing and returns the same state. A line of a newer `gen` whose number the state has passed is the
 * numbering starting over (hostd restarted with its events file full, #984): the run is read from this line on, the
 * rows of the lost stretch are not kept (a call that ended in it would stay "running" for ever).
 */
export function applyRun(state: RunState | undefined, line: RunLine): { state: RunState; gap: boolean } {
	const s = state ?? EMPTY;
	if (line.seq <= s.seq) {
		if (line.gen <= s.gen) return { state: s, gap: false };
		return { state: { ...fold({ ...EMPTY, gen: line.gen }, line), seq: line.seq }, gap: false };
	}
	if (line.seq !== s.seq + 1) return { state: s, gap: true };
	return { state: { ...fold(s, line), seq: line.seq, gen: Math.max(s.gen, line.gen) }, gap: false };
}

/** The state after a `crew_run_since` reply `{events, more}`: its events applied in order from `state`. */
export function applySince(
	state: RunState | undefined,
	reply: { events: unknown[]; more?: boolean },
): RunState {
	let s = state ?? EMPTY;
	for (const raw of reply.events) {
		const line = parseRunLine(raw);
		if (line) s = applyRun(s, line).state;
	}
	return { ...s, more: reply.more === true };
}

/** The rows of a task, in the order the calls started. */
export function toolRows(state: RunState | undefined): ToolRow[] {
	return state?.rows ?? [];
}

/** The call a crewmate is in the middle of, for the "Working" strip: the newest row still running. */
export function currentRow(state: RunState | undefined): ToolRow | undefined {
	return state?.rows.findLast((r) => r.status === "running");
}
