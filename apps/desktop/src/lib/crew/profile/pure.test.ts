// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { effectiveThinking, engineWith, modelEditable, thinkingClamped, thinkingLevels } from "./engine.ts";
import { addMemoryItem, editMemoryItem, memoryItems } from "./memory.ts";
import { checkName } from "./name.ts";
import { parsePhones } from "./reach.ts";
import { chipOf, promptLine, recentTasks, weekStats } from "./week.ts";
import { syncField } from "../settings/autosave.ts";
import { weekCost } from "../settings/usage.ts";

describe("checkName", () => {
	test("trims, and refuses empty and over 40 characters counted as characters", () => {
		expect(checkName("  Bia ")).toEqual({ ok: true, name: "Bia" });
		expect(checkName("   ")).toEqual({ ok: false, reason: "empty" });
		expect(checkName("é".repeat(40)).ok).toBe(true);
		expect(checkName("é".repeat(41))).toEqual({ ok: false, reason: "long", count: 41 });
		// An emoji is one character for hostd (`chars().count()`), not two UTF-16 units.
		expect(checkName("😀".repeat(40)).ok).toBe(true);
	});
});

describe("syncField", () => {
	test("a clean field takes the record, a dirty one keeps its text; the saved reference always moves", () => {
		expect(syncField("a", "a", "b")).toEqual({ value: "b", saved: "b" });
		expect(syncField("typed", "a", "b")).toEqual({ value: "typed", saved: "b" });
	});
});

describe("memory lines", () => {
	const text = "# Notes\n\n- uses bun\n  * nested\nplain line\n";
	test("headings and blank lines are not items; markers are not part of the text", () => {
		expect(memoryItems(text).map((i) => i.text)).toEqual(["uses bun", "nested", "plain line"]);
	});
	test("an edit keeps the marker and indent and touches nothing else", () => {
		const nested = memoryItems(text)[1];
		expect(editMemoryItem(text, nested.line, "changed")).toBe(
			"# Notes\n\n- uses bun\n  * changed\nplain line\n",
		);
	});
	test("an empty edit removes the line; a line break in the text cannot split an item", () => {
		const first = memoryItems(text)[0];
		expect(editMemoryItem(text, first.line, "")).toBe("# Notes\n\n  * nested\nplain line\n");
		expect(editMemoryItem(text, first.line, "a\nb")).toContain("- a b\n");
	});
	test("an edit aimed at a heading line is ignored", () => {
		expect(editMemoryItem(text, 0, "x")).toBe(text);
	});
	test("adding appends a bullet after a final newline or without one", () => {
		expect(addMemoryItem("- a", "b")).toBe("- a\n- b\n");
		expect(addMemoryItem("- a\n\n", "b")).toBe("- a\n- b\n");
		expect(addMemoryItem("", "b")).toBe("- b\n");
		expect(addMemoryItem("- a", "  ")).toBe("- a");
	});
});

describe("engine model", () => {
	test("the engines hostd applies a model for take one", () => {
		for (const agent of ["codex", "opencode", "claude", "omp"]) expect(modelEditable({ agent })).toBe(true);
		expect(modelEditable({ agent: "x", engine: { kind: "codex" } })).toBe(true);
		expect(modelEditable({ agent: "my-agent" })).toBe(false);
	});
	test("a blank model clears it and the provider stays", () => {
		const c = { agent: "opencode", engine: { kind: "opencode", provider: "p", base_url: "u", model: "m" } };
		expect(engineWith(c, { model: "" })).toEqual({ kind: "opencode", provider: "p", base_url: "u" });
		expect(engineWith({ agent: "codex" }, { model: " gpt-5 " })).toEqual({ kind: "codex", model: "gpt-5" });
	});
});

describe("engine thinking level (#1064)", () => {
	const omp = {
		agent: "omp",
		engine: {
			kind: "omp",
			model: "m",
			thinking: "low",
			model_roles: { smol: "p/x" },
			compaction_threshold_tokens: 70000,
			thinking_levels: ["off", "low", "high"],
			effective: { thinking: "low" },
			observed: { thinking: "low" },
		},
	};
	test("a new level keeps every other setting and sends nothing hostd computes", () => {
		expect(engineWith(omp, { thinking: "high" })).toEqual({
			kind: "omp",
			model: "m",
			thinking: "high",
			model_roles: { smol: "p/x" },
			compaction_threshold_tokens: 70000,
		});
	});
	test("editing the model keeps the level, and a blank level goes back to the engine's default", () => {
		expect(engineWith(omp, { model: "n" }).thinking).toBe("low");
		expect(engineWith(omp, { thinking: "" })).not.toHaveProperty("thinking");
	});
	test("the words and the level shown come from the list", () => {
		expect(thinkingLevels(omp)).toEqual(["off", "low", "high"]);
		expect(thinkingLevels({ engine: { kind: "opencode" } })).toEqual([]);
		expect(effectiveThinking(omp)).toBe("low");
		expect(effectiveThinking({})).toBeUndefined();
	});
	test("a level the engine ran differently is told, 'auto' never is", () => {
		const e = (thinking, observed) => ({
			engine: { kind: "omp", thinking, observed: { thinking: observed } },
		});
		expect(thinkingClamped(e("xhigh", "high"))).toBe(true);
		expect(thinkingClamped(e("high", "high"))).toBe(false);
		expect(thinkingClamped(e("auto", "medium"))).toBe(false);
		expect(thinkingClamped({ engine: { kind: "omp", thinking: "low" } })).toBe(false);
	});
});

describe("the week", () => {
	const DAY = 86_400_000;
	const NOW = 100 * DAY;
	const task = (over) => ({
		id: "t",
		ts: NOW - 1000,
		prompt: "p",
		state: "done",
		source: "desktop",
		...over,
	});
	test("counts done tasks and the time of finished ones in the last 7 days only", () => {
		const tasks = [
			task({ finished_at: NOW - 1000, started_at: NOW - 61_000 }),
			task({ state: "failed", finished_at: NOW - 2000, started_at: NOW - 12_000 }),
			task({ ts: NOW - 8 * DAY, finished_at: NOW - 8 * DAY + 5000, started_at: NOW - 8 * DAY }),
		];
		expect(weekStats(tasks, NOW)).toEqual({ done: 1, workedMs: 70_000 });
	});
	test("recent tasks are the newest first", () => {
		const r = recentTasks([task({ id: "a", ts: 1 }), task({ id: "b", ts: 3 }), task({ id: "c", ts: 2 })], 2);
		expect(r.map((t) => t.id)).toEqual(["b", "c"]);
	});
	test("a prompt is cut to its first line and a task state without a chip has none", () => {
		expect(promptLine("  first\nsecond")).toBe("first");
		expect([...promptLine("x".repeat(200))]).toHaveLength(90);
		expect(chipOf("unknown")).toBeNull();
		expect(chipOf("waiting_action")).toBe("waiting");
	});
	test("the cost of the week ignores older records and records without a cost", () => {
		const rec = (days, cost) => ({ ts: (NOW - days * DAY) / 1000, cost_usd: cost });
		expect(weekCost([rec(1, 0.5), rec(3, 0.25), rec(9, 4), rec(2, undefined)], NOW)).toBeCloseTo(0.75);
	});
});

describe("paired phones", () => {
	test("revoked devices are left out and a missing list is empty", () => {
		expect(parsePhones({ devices: [{ name: "A" }, { name: "B", revoked: true }] })).toEqual(["A"]);
		expect(parsePhones(null)).toEqual([]);
	});
});
