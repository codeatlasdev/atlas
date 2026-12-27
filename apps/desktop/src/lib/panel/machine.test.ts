// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import fixture from "../__fixtures__/machine-report.json";
import {
	bytes,
	cacheView,
	hygieneView,
	loadGauge,
	runTrend,
	serviceNote,
	type MachineReport,
} from "./machine.ts";

const report = fixture as MachineReport;

// Contract: __fixtures__/machine-report.json is the REAL serialization of what the `machine_report` command
// returns (crates/atlas-desktop/src/cmds/machine.rs regenerates it with UPDATE_FIXTURES=1). The view reads it as is.
describe("the real machine_report payload", () => {
	test("has the keys the view reads, in the shapes it expects", () => {
		for (const k of [
			"at",
			"cores",
			"load",
			"mem_available_pct",
			"mem_total_bytes",
			"gates",
			"heavy",
			"history",
		]) {
			expect(report[k], k).not.toBeUndefined();
		}
		expect(Object.keys(report.load).sort()).toEqual(["fifteen", "five", "one"]);
		expect(Object.keys(report.gates).sort()).toEqual(["holding", "max_load", "min_mem_pct"]);
		for (const s of report.services) {
			for (const k of ["project", "name", "state", "memory_rss", "memory_trend", "budget_state", "cpu"]) {
				expect(s[k], k).not.toBeUndefined();
			}
		}
		for (const t of report.terminals) {
			for (const k of ["pty", "pid", "cwd", "command", "mem", "cpu"]) expect(t[k], k).not.toBeUndefined();
		}
		// The queue is the heavy_status payload, untouched: the drawer's reader works on it.
		expect(report.heavy.slots).toBe(2);
		expect(report.heavy.running[0].state).toBe("running");
	});

	test("has the task cache block the Cache section reads (#129)", () => {
		expect(Object.keys(report.cache).sort()).toEqual([
			"bytes",
			"entries",
			"hit_rate",
			"hits",
			"max_bytes",
			"misses",
			"projects",
			"saved_7d_ms",
			"saved_ms",
		]);
		expect(Object.keys(report.cache.projects[0]).sort()).toEqual([
			"hit_rate",
			"hits",
			"misses",
			"name",
			"saved_ms",
		]);
	});
});

describe("loadGauge", () => {
	test("says the load against the cores", () => {
		expect(loadGauge(report)).toEqual({ over: false, label: "4.0 of 12 cores" });
	});

	test("is over only when both loads are at the gate, as the queue judges it", () => {
		const at = (one: number, five: number) => loadGauge({ ...report, load: { one, five, fifteen: 1 } }).over;
		expect(at(15, 15)).toBe(true);
		expect(at(15, 14.99)).toBe(false);
		// The build behind the 5-minute figure is over: nothing waits.
		expect(at(2, 20)).toBe(false);
	});

	test("a reading the OS cannot give says so", () => {
		expect(loadGauge({ ...report, load: null })).toEqual({ over: false, label: "no reading" });
	});
});

describe("bytes", () => {
	test("MB under a gigabyte, GB with one decimal below ten", () => {
		expect([bytes(0), bytes(41943040), bytes(943718400), bytes(1426063360), bytes(25769803776)]).toEqual([
			"0 MB",
			"40 MB",
			"900 MB",
			"1.3 GB",
			"24 GB",
		]);
	});
});

describe("serviceNote", () => {
	test("leak beats budget beats a climbing trend; a flat service in budget says nothing", () => {
		const [api, docs, web] = report.services;
		expect(serviceNote(api)).toEqual({ tone: "warn", text: "Over memory_warn · rising +360 MB/min" });
		expect(serviceNote(docs)).toBeNull();
		expect(serviceNote(web)).toBeNull();
		expect(serviceNote({ ...api, memory_leak: "leak suspected: +660 MB over 11 reloads" }).text).toBe(
			"leak suspected: +660 MB over 11 reloads",
		);
		expect(serviceNote({ ...api, budget_state: "over" })).toEqual({
			tone: "error",
			text: "Over max_memory · rising +360 MB/min",
		});
		expect(serviceNote({ ...docs, memory_trend: "rising", memory_trend_mb_min: 40 })).toEqual({
			tone: "warn",
			text: "Rising +40 MB/min",
		});
	});
});

describe("runTrend", () => {
	test("last run against the earlier average: slower, faster or steady (10% dead band)", () => {
		expect(runTrend([100, 100, 100, 130])).toEqual({ kind: "slower", pct: 30 });
		expect(runTrend([100, 100, 100, 70])).toEqual({ kind: "faster", pct: 30 });
		expect(runTrend([100, 100, 100, 105])).toEqual({ kind: "steady", pct: 5 });
		expect(runTrend([100, 100, 100, 110])).toEqual({ kind: "steady", pct: 10 });
	});

	test("one run or an all-zero history has nothing to compare", () => {
		expect(runTrend([])).toBeNull();
		expect(runTrend([240])).toBeNull();
		expect(runTrend([0, 0, 5])).toBeNull();
	});

	test("the fixture's gate history reads as steady-ish: 270 against 270", () => {
		expect(runTrend(report.history[0].secs)).toEqual({ kind: "steady", pct: 0 });
	});
});

describe("hygieneView", () => {
	// #127 is not on main yet: the section is fed by a typed hook that says "not available".
	test("no report (the command does not exist yet, or it failed) is not available, never an error", () => {
		expect(hygieneView(null)).toEqual({ available: false });
	});

	test("a report summarises orphans and the disk the user could free", () => {
		const v = hygieneView({
			orphans: [
				{ pid: 1, start: 1, name: "chrome", session: "s", kind: "browser", label: null, project: "ui" },
				{ pid: 2, start: 1, name: "vite", session: "s", kind: "service", label: null, project: "ui" },
			],
			live: 5,
			projects: [
				{
					root: "/a",
					name: "a",
					target: 3 << 30,
					node_modules: 1 << 30,
					logs: 1 << 20,
					worktrees: [["/a-wt", 2 << 30]],
					indexed: [],
				},
			],
			dirs: [],
			freeable: { dirs_removed: 1, entries_removed: 4, bytes: 5 << 20 },
		});
		expect(v).toEqual({
			available: true,
			orphans: 2,
			live: 5,
			disk: [{ name: "a", bytes: (3 << 30) + (1 << 30) + (1 << 20) + (2 << 30) }],
			freeable: 5 << 20,
		});
	});
});

describe("cacheView", () => {
	const cache = report.cache;

	test("reads the real payload: hit rate, time saved, size against the cap", () => {
		const v = cacheView(cache);
		expect(v.rate).toBe("75%");
		expect(v.hits).toBe("3 hits · 1 miss");
		expect(v.saved).toBe("30s");
		expect(v.savedWeek).toBe("12s");
		expect(v.size).toBe("512 MB of 2.0 GB");
		expect(v.fill).toBeCloseTo(0.25);
		expect(v.full).toBe(false);
		expect(v.projects.map((p) => [p.name, p.detail, p.saved])).toEqual([
			["ui", "100% · 2 hits", "25s"],
			["atlas", "50% · 1 hit · 1 miss", "5s"],
		]);
	});

	test("an unused cache has no rate and says so instead of 0%", () => {
		const v = cacheView({
			...cache,
			hits: 0,
			misses: 0,
			hit_rate: null,
			saved_ms: 0,
			saved_7d_ms: 0,
			projects: [],
		});
		expect(v.rate).toBe("–");
		expect(v.hits).toBe("No runs yet");
		expect(v.saved).toBe("0s");
		expect(v.projects).toEqual([]);
	});

	test("the bar is full-ish past 90% of the cap and never overflows when the store is over it", () => {
		expect(cacheView({ ...cache, bytes: 1.9 * 2048 * 1048576 }).full).toBe(true);
		const over = cacheView({ ...cache, bytes: 3 * cache.max_bytes });
		expect(over.fill).toBe(1);
		expect(over.full).toBe(true);
		// A cap of 0 (cannot happen from the store, but the view must not divide by it).
		expect(cacheView({ ...cache, max_bytes: 0 }).fill).toBe(0);
	});

	test("time saved reads like the queue durations", () => {
		expect(cacheView({ ...cache, saved_ms: 125_000 }).saved).toBe("2m05s");
		expect(cacheView({ ...cache, saved_ms: 3_725_000 }).saved).toBe("1h02m");
	});
});
