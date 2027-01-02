// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import * as fx from "./fixtures.ts";
import { helperRun } from "./helperRun.ts";
import { viewTurn } from "./view.ts";

const child = (id, state, extra = {}) => ({ type: "child", id, kind: "subagent", name: id, state, ...extra });
const turns = (...events) => fx.turns({ input: { id: "t" }, events: [fx.running, ...events] });
const blocks = (run) => viewTurn(run.turn.turn, run.turn.input, { keepOpen: true }).blocks;

// Reported 2026-12-31: a helper opened on an empty screen for minutes.
test("a helper that has said nothing shows the task it was given, and that it is quiet", () => {
	const run = helperRun(
		turns(child("Screens", "running", { title: "Screens", brief: "Draw every screen." })),
		"Screens",
		"omp",
	);
	expect(run.quiet).toBe(true);
	expect(blocks(run)[0]).toMatchObject({
		kind: "sent",
		sent: { text: "Draw every screen.", from: { kind: "parent", name: "omp" } },
	});
});

test("its own calls and those of a helper it started are its own, a neighbour's are not", () => {
	const all = turns(
		child("a", "running", { parent: "call1" }),
		child("b", "running", { parent: "call2" }),
		child("a1", "running", { parent: "a" }),
		{ type: "tool_started", call_id: "x", tool: "Read", summary: "mine.ts", parent: "a" },
		{ type: "tool_started", call_id: "y", tool: "Read", summary: "theirs.ts", parent: "b" },
		{ type: "tool_started", call_id: "z", tool: "Read", summary: "under.ts", parent: "a1" },
	);
	const run = helperRun(all, "a", "omp");
	expect(run.quiet).toBe(false);
	expect(run.beside.map((c) => c.name)).toEqual(["a", "b"]);
	expect(JSON.stringify(run.turn)).not.toContain("theirs.ts");
	expect(blocks(run).find((b) => b.kind === "child").now.summary).toBe("under.ts");
});

test("its result is said once, and a failure is its reason", () => {
	const say = { type: "message", id: "m", text: "All drawn.", last: true, truncated: false, parent: "a" };
	const done = blocks(
		helperRun(turns(child("a", "running"), say, child("a", "done", { result: "All drawn." })), "a", "omp"),
	);
	expect(done.filter((b) => b.kind === "message")).toHaveLength(1);
	const failed = blocks(helperRun(turns(child("a", "failed", { result: "No access" })), "a", "omp"));
	expect(failed.find((b) => b.kind === "error").error.title).toBe("No access");
});

test("the call that started a helper is the helper's row, whatever the engine names the helper", () => {
	const [{ turn }] = turns(
		{ type: "tool_started", call_id: "call1", tool: "task", summary: "" },
		child("Reader", "running", { parent: "call1" }),
		{ type: "tool_ended", call_id: "call1", tool: "task", ok: true },
	);
	expect(viewTurn(turn, { id: "t" }).blocks.map((b) => b.kind)).toEqual(["child"]);
});
