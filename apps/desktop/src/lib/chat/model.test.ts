// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The fold of a conversation (atlas#1544): hostd pushes numbered events and live text over a connection that drops,
 * repeats and replays, and a hostd newer than the app sends types it does not know. Every order of delivery must end in
 * the same turn.
 */
import { describe, expect, test } from "bun:test";
import { applyChunk, applyLine, emptyThread, type Item, type Thread } from "./model.ts";
import { parseChunk, parseLine } from "./wire.ts";

const wire = (seq: number, event: Record<string, unknown>, extra: Record<string, unknown> = {}) => ({
	crewmate_id: "c1",
	task_id: "t1",
	seq,
	ts: 100 + seq,
	event,
	...extra,
});

const RUN = [
	wire(1, { type: "phase", phase: "running" }),
	wire(2, { type: "tool_started", call_id: "a", tool: "Read", summary: "src/cart.ts" }),
	wire(3, { type: "tool_ended", call_id: "a", tool: "Read", ok: true, duration_ms: 20 }),
	wire(4, { type: "something_new", whatever: 1 }),
	wire(5, { type: "tool_started", call_id: "b", tool: "Bash", summary: "bun test" }),
	wire(6, { type: "tool_ended", call_id: "b", tool: "Bash", ok: false, duration_ms: 900 }),
	wire(7, { type: "message", id: "m1", text: "The test fails.", truncated: false, last: true }),
	wire(8, { type: "phase", phase: "done" }),
];

function play(lines: unknown[], thread: Thread = emptyThread()) {
	for (const raw of lines) thread = applyLine(thread, parseLine(raw)!).thread;
	return thread;
}

const items = (t: Thread) => t.turns[0]!.items;
const of = <K extends Item["kind"]>(t: Thread, kind: K) =>
	items(t).filter((i): i is Extract<Item, { kind: K }> => i.kind === kind);

describe("fold", () => {
	test("in order: calls, failure, answer, clock of the turn", () => {
		const t = play(RUN);
		expect(of(t, "tool").map((c) => [c.id, c.status, c.summary])).toEqual([
			["a", "ok", "src/cart.ts"],
			["b", "failed", "bun test"],
		]);
		expect(of(t, "message")[0]).toMatchObject({ text: "The test fails.", last: true });
		expect(t.turns[0]).toMatchObject({ phase: "done", startedAt: 101_000, endedAt: 108_000, seq: 8 });
	});

	test("duplicates and a whole replay change nothing, and return the same object", () => {
		const t = play(RUN);
		expect(play(RUN, t)).toBe(t);
	});

	test("lines that arrive out of order wait for the missing one and converge", () => {
		let t = play(RUN.slice(0, 2));
		const late = applyLine(t, parseLine(RUN[5])!);
		expect(late.gap).toBe(true);
		// What is held is not shown: a call must not end before the reader saw what came first.
		expect(items(late.thread)).toEqual(items(t));
		t = play([RUN[7], RUN[6], RUN[4], RUN[3], RUN[2]], late.thread);
		expect(t.turns).toEqual(play(RUN).turns);
	});

	test("a newer numbering starts the turn over", () => {
		const t = play(RUN);
		const again = play([wire(1, { type: "phase", phase: "running" }, { gen: 1 })], t);
		expect(again.turns[0]).toMatchObject({ seq: 1, gen: 1, phase: "running", items: [] });
		// A line of the old numbering that arrives late is dropped.
		expect(play([wire(9, { type: "phase", phase: "failed" })], again)).toBe(again);
	});

	test("a call whose engine did not say how it ended is not a success", () => {
		const t = play([
			wire(1, { type: "tool_started", call_id: "a", tool: "Bash" }),
			wire(2, { type: "tool_ended", call_id: "a", tool: "Bash", ok: null }),
			wire(3, { type: "tool_started", call_id: "b", tool: "Bash" }),
			wire(4, { type: "phase", phase: "cancelled" }),
		]);
		expect(of(t, "tool").map((c) => c.status)).toEqual(["unknown", "cut"]);
	});

	test("an engine that reuses call ids opens a second row with its own key", () => {
		const t = play([
			wire(1, { type: "tool_started", call_id: "a", tool: "Read" }),
			wire(2, { type: "tool_ended", call_id: "a", tool: "Read", ok: true }),
			wire(3, { type: "tool_started", call_id: "a", tool: "Read" }),
		]);
		expect(new Set(of(t, "tool").map((c) => c.id)).size).toBe(2);
	});

	test("child, reasoning, context, retry and stall", () => {
		const t = play([
			wire(1, { type: "phase", phase: "running" }),
			wire(2, { type: "reasoning", id: "r1", done: false }),
			wire(3, { type: "reasoning", id: "r1", done: true, ms: 1200 }),
			wire(4, {
				type: "child",
				id: "k",
				kind: "delegation",
				name: "Lia",
				state: "running",
				task: { crewmate_id: "c2", task_id: "t9" },
			}),
			wire(5, { type: "context", used: 40, max: 200 }),
			wire(6, { type: "child", id: "k", kind: "delegation", name: "Lia", state: "done", result: "ok" }),
			wire(7, { type: "retrying", why: "rate_limit", attempt: 1, max: 3, delay_ms: 4000 }),
		]);
		expect(of(t, "reasoning")).toMatchObject([{ done: true, ms: 1200 }]);
		expect(of(t, "child")).toMatchObject([
			{
				state: "done",
				result: "ok",
				task: { crewmate: "c2", task: "t9" },
				startedAt: 104_000,
				endedAt: 106_000,
			},
		]);
		expect(t.turns[0]!.context).toEqual({ used: 40, max: 200 });
		expect(t.turns[0]!.retry?.delayMs).toBe(4000);
		expect(
			play([wire(8, { type: "tool_started", call_id: "z", tool: "Read" })], t).turns[0]!.retry,
		).toBeUndefined();
	});

	test("a held call is one item, answered in place", () => {
		const t = play([
			wire(1, { type: "approval_held", req: "q", tool: "Bash", expires_at: 500 }),
			wire(2, { type: "approval_resolved", req: "q", decision: "allow", source: "person" }),
		]);
		expect(of(t, "approval")).toMatchObject([{ decision: "allow", source: "person", expiresAt: 500_000 }]);
	});
});

const chunk = (offset: number, text: string, end = false) =>
	parseChunk({ task_id: "t1", message_id: "m1", offset, text, after_seq: 1, end })!;

describe("live text", () => {
	test("grows, ignores repeats, reports a hole, and the settled message replaces it", () => {
		let t = play([wire(1, { type: "phase", phase: "running" })]);
		t = applyChunk(t, chunk(0, "The test ")).thread;
		expect(applyChunk(t, chunk(0, "The test ")).thread).toBe(t);
		expect(applyChunk(t, chunk(40, "!")).gap).toBe(true);
		t = applyChunk(t, chunk(9, "fails")).thread;
		expect(of(t, "message")[0]).toMatchObject({ text: "The test fails", settled: false });
		t = play([wire(2, { type: "message", id: "m1", text: "The test fails.", last: true })], t);
		t = applyChunk(t, chunk(14, " late")).thread;
		expect(of(t, "message")).toMatchObject([{ text: "The test fails.", settled: true, last: true }]);
	});

	test("a settled message cut at the wire's limit keeps the longer text already heard", () => {
		let t = applyChunk(emptyThread(), chunk(0, "one two three", true)).thread;
		t = play([wire(1, { type: "message", id: "m1", text: "one two", truncated: true })], t);
		expect(of(t, "message")[0]!.text).toBe("one two three");
	});

	test("text stands after the events it was written after", () => {
		let t = play(RUN.slice(0, 3));
		t = applyChunk(
			t,
			parseChunk({ task_id: "t1", message_id: "m1", offset: 0, text: "hi", after_seq: 1 })!,
		).thread;
		expect(items(t).map((i) => i.id)).toEqual(["m1", "a"]);
	});
});
