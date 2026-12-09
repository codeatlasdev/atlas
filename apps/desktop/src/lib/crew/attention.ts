/**
 * Owns: the attention list (`crew_attention`, hostd's `crew::attention`, N2 #696) as the desktop reads it: what needs a
 * person across every crewmate, oldest first, and what answering each means. Pure (no Svelte, no Tauri).
 */

/** `approval` (a held call), `question` (`ask_user`), `card` (a parked task), `budget` (a budget stop), `failed`. */
export type AttentionKind = "approval" | "question" | "card" | "budget" | "failed" | "unknown";

const KINDS = ["approval", "question", "card", "budget", "failed"];

/** What answering takes: the command (`via`) and the values it accepts, or a free `input`. */
export interface AttentionAnswer {
	via: string;
	values?: string[];
	input?: "text" | "secret";
	req?: string;
	ask_id?: string;
}

export interface AttentionEntry {
	id: string;
	kind: AttentionKind;
	/** The card's `kind` for `card` and `budget`. */
	actionKind?: string;
	crewmateId: string;
	crewmateName: string;
	taskId: string;
	/** The tool of a held call (never what it is for). */
	tool?: string;
	/** When it began, in milliseconds. */
	since: number;
	/** Seconds it had waited by hostd's clock when the list was read. */
	ageS: number;
	errorCode?: string;
	answer: AttentionAnswer;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");

/** The list in `reply`, in hostd's order; `null` when it is not a list (an error, not an empty one). */
export function parseAttention(reply: unknown): AttentionEntry[] | null {
	const entries = (reply as { entries?: unknown } | null)?.entries;
	if (!Array.isArray(entries)) return null;
	return entries.map((raw) => {
		const e = raw as Record<string, unknown>;
		const kind = KINDS.includes(e.kind as string) ? (e.kind as AttentionKind) : "unknown";
		return {
			id: str(e.id),
			kind,
			...(typeof e.action_kind === "string" ? { actionKind: e.action_kind } : {}),
			crewmateId: str(e.crewmate_id),
			crewmateName: str(e.crewmate_name),
			taskId: str(e.task_id),
			...(typeof e.tool === "string" ? { tool: e.tool } : {}),
			since: (typeof e.since === "number" ? e.since : 0) * 1000,
			ageS: typeof e.age_s === "number" ? e.age_s : 0,
			...(typeof e.error_code === "string" ? { errorCode: e.error_code } : {}),
			answer: ((e.answer as AttentionAnswer | undefined) ?? { via: "" }) as AttentionAnswer,
		};
	});
}

/** The count a `crew_attention` push carries, `null` for any other event. */
export function parseAttentionPush(ev: unknown): number | null {
	const o = (ev ?? {}) as { ev?: unknown; count?: unknown };
	return o.ev === "crew_attention" && typeof o.count === "number" ? o.count : null;
}

/** How long an entry has waited at `now`: its age when it was read (`readAt`) and the time since. */
export function ageMs(e: AttentionEntry, readAt: number, now: number): number {
	return e.ageS * 1000 + Math.max(0, now - readAt);
}
