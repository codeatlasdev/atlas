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

/** What a `waiting` task waits on (hostd's `on`): a held call, a question of the agent, a delegated task, or a parked card. */
export type WaitOn = "call" | "question" | "child" | "card";

const WAIT_ON = ["call", "question", "child", "card"];

/** One line of the agent's checklist: `active` is the one it is on (hostd's `plan` event, `crew::run_plan`). */
export type PlanStatus = "pending" | "active" | "done";

export interface PlanItem {
	text: string;
	status: PlanStatus;
}

const PLAN_STATUS = ["pending", "active", "done"];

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
	| { type: "phase"; phase: RunPhase; on?: WaitOn }
	| { type: "text"; text: string }
	| { type: "plan"; items: PlanItem[] }
	/** The engine has sent nothing for `secs` seconds (hostd's watchdog); the next event of any other kind says it moved. */
	| { type: "stalled"; secs: number }
	/**
	 * The engine's provider refused and the engine waits `delayMs` before attempt `attempt` of `max` (`why`: `rate_limit`,
	 * `overloaded`, `usage_limit`, ...); `resetsAt` (ms) when the engine says when a usage limit resets. Claude only.
	 */
	| { type: "retrying"; why: string; attempt: number; max: number; delayMs: number; resetsAt?: number }
	| { type: "unknown" };

/** A provider refusal the engine is waiting out, as of the event's time `at` (ms). */
export interface RetryState {
	why: string;
	attempt: number;
	max: number;
	delayMs: number;
	resetsAt?: number;
	at: number;
}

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
	/** The number of the event that opened the row: where it stands among the reply's messages (`crew_text.after_seq`). */
	seq: number;
	callId: string;
	tool: string;
	summary?: string;
	status: ToolStatus;
	durationMs?: number;
	startedAt: number;
}

/** A call that waited for a person: when it was held and, once answered, what was decided and by whom. */
export interface ApprovalEntry {
	req: string;
	/** `""` when only the answer was seen. */
	tool: string;
	/** The number of the event that held it. */
	seq: number;
	heldAt: number;
	expiresAt: number;
	/** `allow`, `deny` or `timeout`; absent while it waits. */
	decision?: string;
	/** Who decided: `person`, `policy`, `mode`, `grant`, or `none` for a timeout. */
	source?: string;
	resolvedAt?: number;
}

/** What the desktop knows of one task's run. */
export interface RunState {
	/** The newest sequence number applied; the next one hostd pushes is this plus one. */
	seq: number;
	/** The numbering `seq` is in (see {@link RunLine.gen}); a higher one on a line starts the task's run over. */
	gen: number;
	rows: ToolRow[];
	phase?: RunPhase;
	/** What the task waits on while `phase` is `waiting` (hostd's `on`); absent otherwise and from a hostd that does not say. */
	waitingOn?: WaitOn;
	/** The number of the event where the task last began waiting on a question: where the agent's question stands. */
	askSeq?: number;
	/** Every call that was held for a person, oldest first: the ones without a `decision` still wait. */
	approvals: ApprovalEntry[];
	/** The final reply, once the task settled. */
	text?: string;
	/** The agent's checklist as it stands: each `plan` event is the whole list, so the latest one is all there is. */
	plan?: PlanItem[];
	/** How long the engine has been silent (seconds), while it is: set by a `stalled` event, gone with the next event. */
	stalledSecs?: number;
	/** When that silence began (ms, the event's time less `stalledSecs`): hostd says it once, the silence keeps growing. */
	stalledSince?: number;
	/** The provider refusal the engine is waiting out, while it is: set by a `retrying` event, gone with the next one of the task. */
	retry?: RetryState;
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
		case "phase": {
			const on = WAIT_ON.includes(raw.on as string) ? (raw.on as WaitOn) : undefined;
			return {
				type: "phase",
				phase: PHASES.includes(raw.phase as string) ? (raw.phase as RunPhase) : "unknown",
				...(on ? { on } : {}),
			};
		}
		case "text":
			return { type: "text", text: asString(raw.text) ?? "" };
		case "plan": {
			const items: PlanItem[] = [];
			for (const it of Array.isArray(raw.items) ? (raw.items as Record<string, unknown>[]) : []) {
				const text = asString(it?.text)?.trim();
				if (!text) continue;
				const status = PLAN_STATUS.includes(it.status as string) ? (it.status as PlanStatus) : "pending";
				items.push({ text, status });
			}
			return { type: "plan", items };
		}
		case "stalled":
			return { type: "stalled", secs: asNum(raw.secs) ?? 0 };
		case "retrying": {
			const resets = asNum(raw.resets_at);
			return {
				type: "retrying",
				why: asString(raw.why) ?? "",
				attempt: asNum(raw.attempt) ?? 0,
				max: asNum(raw.max) ?? 0,
				delayMs: asNum(raw.delay_ms) ?? 0,
				...(resets !== null ? { resetsAt: resets * 1000 } : {}),
			};
		}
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

const EMPTY: RunState = { seq: 0, gen: 0, rows: [], approvals: [] };

function fold(s: RunState, line: RunLine): RunState {
	const e = line.event;
	if (e.type === "stalled") return { ...s, stalledSecs: e.secs, stalledSince: line.ts - e.secs * 1000 };
	if (e.type === "retrying") {
		const { stalledSecs: _quiet, stalledSince: _since, ...rest } = s;
		const { type: _t, ...retry } = e;
		return { ...rest, retry: { ...retry, at: line.ts } };
	}
	// Anything else the task does is the proof that it moved again (a silence while it waits out a refusal is not).
	if ((s.stalledSecs !== undefined || s.retry !== undefined) && e.type !== "unknown") {
		const { stalledSecs: _quiet, stalledSince: _since, retry: _retry, ...moving } = s;
		return foldEvent(moving, line);
	}
	return foldEvent(s, line);
}

function foldEvent(s: RunState, line: RunLine): RunState {
	const e = line.event;
	switch (e.type) {
		case "tool_started": {
			// The same id again while its row still runs is the same call; after it ended it is a new one (an engine that
			// numbers its calls per process reuses ids).
			if (s.rows.some((r) => r.callId === e.call_id && r.status === "running")) return s;
			const row: ToolRow = {
				seq: line.seq,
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
					seq: line.seq,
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
		case "approval_held": {
			if (s.approvals.some((a) => a.req === e.req && a.decision === undefined)) return s;
			const held: ApprovalEntry = {
				req: e.req,
				tool: e.tool,
				seq: line.seq,
				heldAt: line.ts,
				expiresAt: e.expires_at,
			};
			return { ...s, approvals: [...s.approvals, held] };
		}
		case "approval_resolved": {
			const decided = { decision: e.decision, source: e.source, resolvedAt: line.ts };
			const i = s.approvals.findLastIndex((a) => a.req === e.req && a.decision === undefined);
			if (i < 0) {
				// Its hold was not seen: the answer alone is still a line in the thread.
				const entry: ApprovalEntry = {
					req: e.req,
					tool: "",
					seq: line.seq,
					heldAt: line.ts,
					expiresAt: 0,
					...decided,
				};
				return { ...s, approvals: [...s.approvals, entry] };
			}
			const approvals = s.approvals.slice();
			approvals[i] = { ...approvals[i], ...decided };
			return { ...s, approvals };
		}
		case "phase": {
			const waitingOn = e.phase === "waiting" ? e.on : undefined;
			const { waitingOn: _before, ...rest } = s;
			return {
				...rest,
				phase: e.phase,
				...(waitingOn ? { waitingOn } : {}),
				...(waitingOn === "question" ? { askSeq: line.seq } : {}),
			};
		}
		case "text":
			return { ...s, text: e.text };
		case "plan":
			return { ...s, plan: e.items };
		case "stalled":
		case "retrying":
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

/** Calls held for a person that nobody has answered yet, oldest first. */
export function pendingApprovals(state: RunState | undefined): ApprovalEntry[] {
	return state?.approvals.filter((a) => a.decision === undefined) ?? [];
}

/** The call a crewmate is in the middle of, for the "Working" strip: the newest row still running. */
export function currentRow(state: RunState | undefined): ToolRow | undefined {
	return state?.rows.findLast((r) => r.status === "running");
}
