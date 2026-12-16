// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { failureSentence, finishedSteps, taskHasTerminal, workedMs } from "./taskOutcome.ts";

describe("what a failed task says", () => {
	test("hostd's own codes are sentences, in words a person acts on", () => {
		expect(failureSentence({ error_code: "crew.approval.expired", error: "x" })).toContain(
			"no one answered in time",
		);
		expect(failureSentence({ error_code: "crew.approval.session_gone", error: "x" })).toContain(
			"session could not be found",
		);
		expect(failureSentence({ error_code: "crew.card.expired", error: "x" })).toContain(
			"started by an automation",
		);
		// A budget stop keeps its own wording.
		expect(failureSentence({ error_code: "crew.budget.stopped", error: "stopped" })).toBe(
			"Stopped from its budget card.",
		);
	});

	test("an error without a code is shown as it came, cut when it is a wall, and none is one plain word", () => {
		expect(failureSentence({ error: " engine exited with 1 " })).toBe("engine exited with 1");
		const wall = failureSentence({ error: "e".repeat(900) });
		expect(wall.length).toBe(401);
		expect(wall.endsWith("…")).toBe(true);
		expect(failureSentence({})).toBe("Failed");
	});
});

describe("what finished before it stopped", () => {
	const row = (status) => ({ status });
	test("counts the calls that ended well; an older server's steps are the count it has", () => {
		expect(finishedSteps({ rows: [row("ok"), row("failed"), row("running"), row("ok")] }, [])).toBe(2);
		expect(finishedSteps(undefined, [1, 2, 3])).toBe(3);
		expect(finishedSteps({ rows: [] }, undefined)).toBe(0);
	});
});

describe("how long it worked", () => {
	test("is what the engine reported, else from start to end, else unknown", () => {
		expect(workedMs({ usage: { duration_ms: 5000 }, started_at: 1, finished_at: 99_999 })).toBe(5000);
		expect(workedMs({ started_at: 1000, finished_at: 4000 })).toBe(3000);
		expect(workedMs({ started_at: 1000 })).toBeUndefined();
	});
});

describe("the terminal of a task", () => {
	const ada = { name: "Ada" };
	test("only a task running in a terminal has one: not a headless engine, not a task that ended or has not started", () => {
		const running = { state: "running", pane: "crew:c1:t1" };
		expect(taskHasTerminal(ada, running)).toBe(true);
		expect(taskHasTerminal({ ...ada, engine: { kind: "claude" } }, running)).toBe(false);
		expect(taskHasTerminal(ada, { ...running, state: "done" })).toBe(false);
		expect(taskHasTerminal(ada, { state: "running" })).toBe(false);
	});
});
