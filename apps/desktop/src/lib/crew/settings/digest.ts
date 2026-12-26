/**
 * Digests and the value report of one crew server (`crew_value`, `crew_digest_get`, `crew_digest_set`,
 * `crew_digest_list`, cap `crew_value`, #701). The report says what hostd recorded and nothing else: a figure the
 * records do not hold is absent from the reply, and `figures` leaves it out of the screen too (never "0").
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";

export type DigestScope =
	| { kind: "crew" }
	| { kind: "group"; id: string }
	| { kind: "team"; id: string }
	| { kind: "crewmate"; id: string };

export interface DigestEntry {
	id: string;
	name?: string;
	cron: string;
	tz?: string;
	scope: DigestScope;
	enabled: boolean;
	next_fire?: number;
	last_period_end?: number;
}

export interface DigestConfig {
	digests: DigestEntry[];
	lookup: boolean;
	/** Why `digests/config.json` cannot be used: nothing is sent until it is fixed. */
	error?: string;
}

export interface Basis {
	source: string;
	partial?: boolean;
	covered_from?: number;
}

export interface ValueReport {
	version: number;
	generated_at: number;
	live: boolean;
	scope: DigestScope;
	window: { from: number; until: number; tz?: string; capped?: boolean };
	tasks: {
		done: number;
		quiet: number;
		failed: number;
		cancelled: number;
		by_source?: Record<string, number>;
		now: { in_progress: number; parked: number };
		failed_list?: {
			crewmate_id: string;
			crewmate: string;
			task_id: string;
			error_code?: string;
			error?: string;
			url?: string;
		}[];
		failed_more?: number;
	};
	needs_you: {
		now?: { count: number; oldest_age_s?: number; by_kind: Record<string, number>; partial?: boolean };
		decided?: {
			asked: number;
			person: number;
			policy: number;
			system: number;
			expired: number;
			median_wait_s?: number;
		};
	};
	work?: {
		prs_opened: { url: string; crewmate_id: string; task_id: string; state: string; checked_at?: number }[];
		files_changed: number;
		additions: number;
		deletions: number;
		gate?: { passed: number; failed: number; not_run: number };
	};
	spend?: {
		tokens: { input?: number; output?: number; cache_read?: number; cache_write?: number };
		turns: number;
		usd?: number;
		usd_turns?: number;
	};
	elapsed?: {
		tasks: number;
		sum_s: number;
		median_s: number;
		max_s: number;
		unknown?: number;
		waits?: { tasks: number; waited_s: number; work_s: number };
	};
	skipped?: { by_reason?: Record<string, number>; dropped?: number; budget_stops?: number };
	rows: ({
		crewmate_id: string;
		name: string;
		done: number;
		quiet: number;
		failed: number;
		cancelled: number;
	} & {
		spend?: ValueReport["spend"];
	})[];
	basis: Record<string, Basis>;
	not_measured: string[];
}

/** A digest that was made (`crew_digest_list`). */
export interface DigestEntryMade {
	id: string;
	until: number;
	sent: boolean;
	reason?: string;
	report?: ValueReport;
}

/** The server lists `crew_value` in `info.caps`. */
export function hasValueCap(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes("crew_value");
}

export async function serverHasDigests(hostKey: string): Promise<boolean> {
	try {
		const { caps } = await hostCall<{ caps?: unknown }>("info", { host: hostKey });
		return hasValueCap(caps);
	} catch {
		return false;
	}
}

export async function loadDigestConfig(hostKey: string): Promise<DigestConfig> {
	const r = await hostCall<DigestConfig>("crew_digest_get", { host: hostKey });
	return { digests: Array.isArray(r.digests) ? r.digests : [], lookup: r.lookup !== false, error: r.error };
}

export async function saveDigestConfig(
	hostKey: string,
	change: { digests?: DigestEntry[]; lookup?: boolean },
): Promise<DigestConfig> {
	// What hostd computes (next_fire, last_period_end) is not part of the file.
	const digests = change.digests?.map(({ next_fire: _n, last_period_end: _l, ...e }) => e);
	const r = await hostCall<DigestConfig>("crew_digest_set", {
		host: hostKey,
		digests,
		lookup: change.lookup,
	});
	return { digests: r.digests ?? [], lookup: r.lookup !== false, error: r.error };
}

export async function loadReport(
	hostKey: string,
	spanS: number,
	now = Math.floor(Date.now() / 1000),
): Promise<ValueReport> {
	const r = await hostCall<ValueReport>("crew_value", { host: hostKey, since: now - spanS, until: now });
	if (r.work?.prs_opened) r.work.prs_opened = dedupeBy(r.work.prs_opened, (p) => p.url);
	return r;
}

export async function loadHistory(hostKey: string, limit = 10): Promise<DigestEntryMade[]> {
	const r = await hostCall<{ entries?: DigestEntryMade[] }>("crew_digest_list", { host: hostKey, limit });
	return Array.isArray(r.entries) ? dedupeBy(r.entries, (e) => `${e.id}:${e.until}`) : [];
}

// ── the screen's one digest: off, daily or weekly at a time ──────────────────────────────────────────────────

export type Preset = "daily" | "weekly";
/** The id of the digest this screen manages; any other digest (made with the CLI or by hand) is left as it is. */
export const MAIN_ID = "main";

const HHMM = /^([01]?\d|2[0-3]):([0-5]\d)$/;

/** The digest `preset` at `time` (`HH:MM`) on the clock of `tz`; `null` for a time that is not one. */
export function presetEntry(preset: Preset, time: string, tz?: string): DigestEntry | null {
	const m = HHMM.exec(time);
	if (!m) return null;
	const [, h, min] = m;
	return {
		id: MAIN_ID,
		cron: `${Number(min)} ${Number(h)} * * ${preset === "weekly" ? "1" : "*"}`,
		...(tz ? { tz } : {}),
		scope: { kind: "crew" },
		enabled: true,
	};
}

/** `daily` or `weekly` at `HH:MM` when `cron` is one of the two shapes the screen writes; `null` for any other. */
export function presetOf(cron: string): { preset: Preset; time: string } | null {
	const m = /^(\d{1,2}) (\d{1,2}) \* \* (\*|1)$/.exec(cron.trim());
	if (!m) return null;
	const [, min, h, dow] = m;
	if (Number(min) > 59 || Number(h) > 23) return null;
	return {
		preset: dow === "1" ? "weekly" : "daily",
		time: `${String(Number(h)).padStart(2, "0")}:${String(Number(min)).padStart(2, "0")}`,
	};
}

/** The list to store when the screen sets `entry` (or turns the digest off with `null`): other digests are kept. */
export function withMain(digests: DigestEntry[], entry: DigestEntry | null): DigestEntry[] {
	const rest = digests.filter((d) => d.id !== MAIN_ID);
	return entry ? [...rest, entry] : rest;
}

// ── what a report shows ──────────────────────────────────────────────────────────────────────────────────────

/** A line of the preview: `id` picks the sentence, `v` its numbers (already plain values). */
export interface Figure {
	id:
		| "counts"
		| "cancelled"
		| "failed"
		| "needs"
		| "prs"
		| "gate"
		| "approvals"
		| "tokens"
		| "cost"
		| "elapsed"
		| "waits"
		| "skipped";
	v: Record<string, string | number>;
}

/** `3h 05m`, `12m`, `45s`. */
export function duration(s: number): string {
	const h = Math.floor(s / 3600);
	const m = Math.floor((s % 3600) / 60);
	if (h > 0) return `${h}h ${String(m).padStart(2, "0")}m`;
	return m > 0 ? `${m}m` : `${s}s`;
}

export function compactTokens(n: number): string {
	if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
	return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}

/** The lines `report` holds a figure for, in the order the digest prints them. A section the report lacks has no line. */
export function figures(r: ValueReport): Figure[] {
	const out: Figure[] = [];
	const t = r.tasks;
	out.push({
		id: "counts",
		v: { done: t.done, quiet: t.quiet, failed: t.failed, needs: r.needs_you.now?.count ?? 0 },
	});
	if (t.cancelled > 0) out.push({ id: "cancelled", v: { n: t.cancelled } });
	if (t.failed_list?.length)
		out.push({ id: "failed", v: { n: t.failed_list.length + (t.failed_more ?? 0) } });
	const now = r.needs_you.now;
	if (now && now.count > 0) {
		out.push({ id: "needs", v: { n: now.count, age: duration(now.oldest_age_s ?? 0) } });
	}
	const w = r.work;
	if (w?.prs_opened.length) {
		const count = (s: string) => w.prs_opened.filter((p) => p.state === s).length;
		out.push({
			id: "prs",
			v: {
				n: w.prs_opened.length,
				merged: count("merged"),
				closed: count("closed"),
				open: count("open"),
				unknown: count("unknown"),
			},
		});
	}
	if (w?.gate) out.push({ id: "gate", v: { ...w.gate } });
	const d = r.needs_you.decided;
	if (d)
		out.push({
			id: "approvals",
			v: { person: d.person, policy: d.policy, system: d.system, expired: d.expired },
		});
	const s = r.spend;
	if (s && (s.tokens.input !== undefined || s.tokens.output !== undefined)) {
		out.push({ id: "tokens", v: { tokens: compactTokens((s.tokens.input ?? 0) + (s.tokens.output ?? 0)) } });
	}
	if (s?.usd !== undefined) {
		out.push({ id: "cost", v: { usd: s.usd.toFixed(2), usd_turns: s.usd_turns ?? 0, turns: s.turns } });
	}
	const e = r.elapsed;
	if (e && e.tasks > 0) {
		if (e.waits) {
			out.push({
				id: "waits",
				v: {
					elapsed: duration(e.sum_s),
					n: e.tasks,
					work: duration(e.waits.work_s),
					waited: duration(e.waits.waited_s),
					m: e.waits.tasks,
				},
			});
		} else {
			out.push({ id: "elapsed", v: { elapsed: duration(e.sum_s), n: e.tasks } });
		}
	}
	const k = r.skipped;
	if (k) {
		const by = Object.values(k.by_reason ?? {}).reduce((a, b) => a + b, 0);
		out.push({ id: "skipped", v: { skipped: by, dropped: k.dropped ?? 0, stops: k.budget_stops ?? 0 } });
	}
	return out;
}

/** The sections whose source lost its oldest lines: which file and the first moment it still covers. */
export function partials(r: ValueReport): { source: string; from: number }[] {
	// Several figures share a source: one note each, from the latest start (the least it covers).
	return dedupeBy(
		Object.values(r.basis)
			.filter((b) => b.partial && typeof b.covered_from === "number")
			.map((b) => ({ source: b.source, from: b.covered_from as number })),
		(n) => n.source,
		(a, b) => (b.from > a.from ? b : a),
	);
}
