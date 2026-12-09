/**
 * Owns: applying a `crew_sync` reply (R12 #709) to what the desktop holds: the crewmates of a server and one crewmate's
 * tasks. Pure. Objects replace by id, so a page that is delivered twice (the cursor is read before the data) changes
 * nothing the second time.
 */

/** The capability a crew server reports in `info.caps` when it answers `crew_sync`. */
export const SYNC_CAP = "crew_sync";

export function hasSync(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(SYNC_CAP);
}

export type SyncReply =
	| { state: "unchanged"; cursor: string }
	| { state: "snapshot"; cursor: string; reason: string }
	| {
			state: "delta";
			cursor: string;
			crewmates: { id: string }[];
			removed: string[];
			tasks: { crewmate_id: string; task: { id: string; ts: number } }[];
			tasks_changed: string[];
			groups: string[];
			crew?: { paused: boolean };
			more: boolean;
	  };

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);

/** The reply as a typed value, or `null` when it is not one (a newer hostd's state this build does not know). */
export function parseSync(raw: unknown): SyncReply | null {
	const o = raw as Record<string, unknown> | null;
	if (!o || typeof o !== "object" || typeof o.cursor !== "string") return null;
	switch (o.state) {
		case "unchanged":
			return { state: "unchanged", cursor: o.cursor };
		case "snapshot":
			return { state: "snapshot", cursor: o.cursor, reason: typeof o.reason === "string" ? o.reason : "" };
		case "delta": {
			const crew = o.crew as { paused?: unknown } | undefined;
			return {
				state: "delta",
				cursor: o.cursor,
				crewmates: Array.isArray(o.crewmates) ? (o.crewmates as { id: string }[]) : [],
				removed: strings(o.removed),
				tasks: Array.isArray(o.tasks) ? (o.tasks as never) : [],
				tasks_changed: strings(o.tasks_changed),
				groups: strings(o.groups),
				...(crew && typeof crew.paused === "boolean" ? { crew: { paused: crew.paused } } : {}),
				more: o.more === true,
			};
		}
		default:
			return null;
	}
}

/** `rows` with the changed crewmates replaced (or added at the end) and the removed ones gone. */
export function mergeRows<T extends { id: string }>(rows: T[], changed: T[], removed: string[]): T[] {
	const gone = new Set(removed);
	const byId = new Map(changed.map((r) => [r.id, r]));
	const out = rows.filter((r) => !gone.has(r.id)).map((r) => byId.get(r.id) ?? r);
	for (const r of changed) if (!rows.some((x) => x.id === r.id) && !gone.has(r.id)) out.push(r);
	return out;
}

/** `tasks` (newest first, by creation) with the changed ones replaced, or inserted where their creation puts them. */
export function mergeTasks<T extends { id: string; ts: number }>(tasks: T[], changed: T[]): T[] {
	const out = tasks.slice();
	for (const t of changed) {
		const i = out.findIndex((x) => x.id === t.id);
		if (i >= 0) {
			out[i] = t;
			continue;
		}
		const at = out.findIndex((x) => x.ts < t.ts);
		if (at < 0) out.push(t);
		else out.splice(at, 0, t);
	}
	return out;
}
