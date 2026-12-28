// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The turns as one list of rows. A delta in one turn must not derive the other 499 again. */
import { describe, expect, test } from "bun:test";
import { applyLine, emptyThread, type Thread } from "./model.ts";
import { createRows, type TurnData } from "./rows.ts";
import { parseLine } from "./wire.ts";

let thread: Thread = emptyThread();
const send = (turn: string, seq: number, event: Record<string, unknown>) =>
	(thread = applyLine(thread, parseLine({ task_id: turn, seq, ts: seq, event })!).thread);

describe("rows", () => {
	test("order, unique keys, and untouched turns keep their rows", () => {
		send("t1", 1, { type: "phase", phase: "running" });
		send("t1", 2, { type: "message", id: "m", text: "hi", last: true });
		send("t1", 3, { type: "phase", phase: "done" });
		send("t2", 1, { type: "phase", phase: "running" });
		const inputs = [
			{ id: "t1", sent: { text: "a" } },
			{ id: "t2", sent: { text: "b" } },
		];
		const data = (): TurnData[] => inputs.map((input, i) => ({ input, turn: thread.turns[i] }));
		const rows = createRows();
		const first = rows(data(), {});
		expect(first.map((r) => r.key)).toEqual([
			"t1:sent",
			"t1:head",
			"t1:m:m",
			"t2:sent",
			"t2:head",
			"t2:live",
		]);
		send("t2", 2, { type: "tool_started", call_id: "c", tool: "Read", summary: "x" });
		const second = rows(data(), {});
		expect(second[0]).toBe(first[0]!);
		expect(second.at(-1)).not.toBe(first.at(-1));
		// The fold setting is part of what a turn looks like.
		expect(rows(data(), { keepOpen: true })[0]).not.toBe(second[0]);
	});
});
