// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { engineWithModel, modelEditable } from "./engine.ts";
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
	test("only the engines hostd writes a model for take one", () => {
		expect(modelEditable({ agent: "codex" })).toBe(true);
		expect(modelEditable({ agent: "opencode" })).toBe(true);
		expect(modelEditable({ agent: "claude" })).toBe(false);
		expect(modelEditable({ agent: "omp" })).toBe(false);
		expect(modelEditable({ agent: "x", engine: { kind: "codex" } })).toBe(true);
	});
	test("a blank model clears it and the provider stays", () => {
		const c = { agent: "opencode", engine: { kind: "opencode", provider: "p", base_url: "u", model: "m" } };
		expect(engineWithModel(c, "")).toEqual({ kind: "opencode", provider: "p", base_url: "u" });
		expect(engineWithModel({ agent: "codex" }, "gpt-5")).toEqual({ kind: "codex", model: "gpt-5" });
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
