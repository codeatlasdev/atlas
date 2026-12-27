import { formatNumber } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import { human, type HeavyStatus } from "./heavy.ts";

/**
 * The Machine view (#129): why the machine is slow and what each agent runs. These are the shapes the
 * `machine_report` command returns (snake_case, as serialized by Rust; pinned by
 * `__fixtures__/machine-report.json`), and the pure logic the view draws from.
 */

export interface MachineService {
	/** The registry entry: two folders may share a name, never an id. */
	project_id: string;
	project: string;
	name: string;
	state: string;
	/** Bytes of the process tree. */
	memory_rss: number | null;
	memory_trend: "rising" | "flat" | "falling" | null;
	memory_trend_mb_min: number | null;
	budget_state: "ok" | "warn" | "over";
	memory_leak: string | null;
	/** Percent of one core (can exceed 100). */
	cpu: number | null;
}

export interface MachineTerminal {
	pty: string;
	pid: number;
	cwd: string;
	command: string;
	created_at: number;
	/** Bytes of the process tree, null when it could not be sampled. */
	mem: number | null;
	/** Percent of one core. */
	cpu: number | null;
}

export interface MachineRunHistory {
	label: string;
	/** Seconds per run, oldest first. */
	secs: number[];
	avg_s: number;
	last_s: number;
	max_s: number;
}

export interface MachineCacheProject {
	name: string;
	hits: number;
	misses: number;
	saved_ms: number;
	/** Whole percent, null before the first run. */
	hit_rate: number | null;
}

/** The task cache (#126); `atlas cache status`. */
export interface MachineCache {
	entries: number;
	bytes: number;
	max_bytes: number;
	hits: number;
	misses: number;
	/** Whole percent of runs served from the cache, null before the first run. */
	hit_rate: number | null;
	saved_ms: number;
	/** Saved over the last 7 days. */
	saved_7d_ms: number;
	/** Most time saved first. */
	projects: MachineCacheProject[];
}

export interface MachineReport {
	/** Unix ms. */
	at: number;
	cores: number;
	load: { one: number; five: number; fifteen: number } | null;
	mem_available_pct: number | null;
	mem_total_bytes: number | null;
	gates: { max_load: number | null; min_mem_pct: number | null; holding: "load" | "memory" | null };
	heavy: HeavyStatus;
	history: MachineRunHistory[];
	services: MachineService[];
	terminals: MachineTerminal[];
	cache: MachineCache;
}

const MB = 1 << 20;
const GB = 1 << 30;

/** `40 MB`, `900 MB`, `1.3 GB`, `24 GB`. */
export function bytes(n: number): string {
	if (n < GB) return `${Math.round(n / MB)} MB`;
	const g = n / GB;
	return g < 10 ? `${g.toFixed(1)} GB` : `${Math.round(g)} GB`;
}

const clamp = (n: number) => Math.min(1, Math.max(0, n));

/**
 * The 5-minute load against the cores; past the gate (`max_load`) a heavy job waits, judged on the lower of the 1 and
 * 5-minute loads as the queue does (`heavy::gate_load`).
 */
export function loadGauge(r: MachineReport): { over: boolean; label: string } {
	if (!r.load) return { over: false, label: m.panel_machine_no_reading() };
	const { one, five } = r.load;
	const max = r.gates.max_load;
	return {
		over: max != null && Math.min(one, five) >= max,
		label: m.panel_machine_load_cores({
			load: formatNumber(five, { minimumFractionDigits: 1, maximumFractionDigits: 1 }),
			cores: r.cores,
		}),
	};
}

export interface Note {
	tone: "warn" | "error";
	text: string;
}

/**
 * The line a service row adds, or null: a leak suspicion first (the actionable one), then a budget overrun
 * (with the climb when there is one), then a climbing trend. A flat service in budget stays quiet.
 */
export function serviceNote(s: MachineService): Note | null {
	const rate =
		s.memory_trend === "rising" && s.memory_trend_mb_min != null
			? `+${Math.round(s.memory_trend_mb_min)} MB/min`
			: null;
	if (s.memory_leak) return { tone: "warn", text: s.memory_leak };
	if (s.budget_state === "over")
		return {
			tone: "error",
			text: rate ? m.panel_machine_over_max_rising({ rate }) : m.panel_memory_over_max(),
		};
	if (s.budget_state === "warn")
		return {
			tone: "warn",
			text: rate ? m.panel_machine_over_warn_rising({ rate }) : m.panel_memory_over_warn(),
		};
	return rate ? { tone: "warn", text: m.panel_memory_rising({ rate }) } : null;
}

const pct = (r: number | null) => (r == null ? "–" : `${r}%`);
const saved = (ms: number) => human(Math.round(ms / 1000));

/** The store is "nearly full" from here: the next runs evict the least recently used entries. */
const CACHE_FULL = 0.9;

export interface CacheRow {
	name: string;
	/** `75% · 3 hits · 1 miss`. */
	detail: string;
	saved: string;
}

export interface CacheViewModel {
	/** Hit rate, `–` before the first run. */
	rate: string;
	hits: string;
	saved: string;
	savedWeek: string;
	/** `512 MB of 2.0 GB`. */
	size: string;
	/** 0..1 of the bar; never past the end when the store is over its cap. */
	fill: number;
	full: boolean;
	projects: CacheRow[];
}

/** What the Cache section draws, from the report's `cache` block. */
export function cacheView(c: MachineCache): CacheViewModel {
	const fill = c.max_bytes > 0 ? clamp(c.bytes / c.max_bytes) : 0;
	return {
		rate: pct(c.hit_rate),
		hits:
			c.hits + c.misses === 0
				? m.panel_machine_cache_no_runs()
				: `${m.panel_machine_hits({ count: c.hits })} · ${m.panel_machine_misses({ count: c.misses })}`,
		saved: saved(c.saved_ms),
		savedWeek: saved(c.saved_7d_ms),
		size: m.panel_machine_cache_size({ used: bytes(c.bytes), max: bytes(c.max_bytes) }),
		fill,
		full: c.max_bytes > 0 && c.bytes / c.max_bytes >= CACHE_FULL,
		projects: c.projects.map((p) => ({
			name: p.name,
			detail: `${[pct(p.hit_rate), m.panel_machine_hits({ count: p.hits })].join(" · ")}${p.misses ? ` · ${m.panel_machine_misses({ count: p.misses })}` : ""}`,
			saved: saved(p.saved_ms),
		})),
	};
}

export interface RunTrend {
	kind: "slower" | "faster" | "steady";
	/** Whole percent against the average of the earlier runs. */
	pct: number;
}

/** A change within this fraction of the earlier average is noise (the machine's load varies run to run). */
const STEADY = 0.1;

/**
 * The last run of a label against the average of the ones before it, so a regression in tooling speed
 * shows. Null when there is nothing earlier to compare with (or the earlier runs took no time).
 */
export function runTrend(secs: number[]): RunTrend | null {
	if (secs.length < 2) return null;
	const earlier = secs.slice(0, -1);
	const avg = earlier.reduce((a, b) => a + b, 0) / earlier.length;
	if (avg <= 0) return null;
	const delta = (secs[secs.length - 1] - avg) / avg;
	const pct = Math.round(Math.abs(delta) * 100);
	return { kind: Math.abs(delta) <= STEADY ? "steady" : delta > 0 ? "slower" : "faster", pct };
}

/**
 * `hygiene_report` (#127, `atlas doctor --hygiene`) as the Machine view needs it. That command is its own
 * feature; until it exists in the app the section reads "not available" (`hygieneView(null)`).
 */
export interface HygieneReport {
	orphans: { pid: number; name: string; kind: string | null; project: string | null }[];
	/** Tagged processes of live sessions. */
	live: number;
	projects: {
		root: string;
		name: string;
		target: number;
		node_modules: number;
		logs: number;
		worktrees: [string, number][];
	}[];
	freeable: { dirs_removed: number; entries_removed: number; bytes: number };
}

export type HygieneView =
	| { available: false }
	| {
			available: true;
			orphans: number;
			live: number;
			/** Disk per project: `target/`, `node_modules`, logs and worktrees. */
			disk: { name: string; bytes: number }[];
			/** What a fix would free. */
			freeable: number;
	  };

export function hygieneView(r: HygieneReport | null): HygieneView {
	if (!r) return { available: false };
	return {
		available: true,
		orphans: r.orphans.length,
		live: r.live,
		disk: r.projects.map((p) => ({
			name: p.name,
			bytes: p.target + p.node_modules + p.logs + p.worktrees.reduce((a, [, b]) => a + b, 0),
		})),
		freeable: r.freeable.bytes,
	};
}
