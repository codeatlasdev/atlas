// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { START_GATE_CAP, hasStartGate } from "./startGate.ts";
import { taskNotification } from "./notify.ts";

// A quiet run (#690) tells nobody: the desktop's own system notification included.
describe("the notification of a finished task", () => {
	test("a done task says its result, a failed one its error", () => {
		expect(taskNotification("Ana", { id: "t", state: "done", result: "All  good\nnow" })).toEqual({
			title: "Ana · done",
			body: "All good now",
		});
		expect(taskNotification("Ana", { id: "t", state: "failed", error: "boom" })).toEqual({
			title: "Ana · failed",
			body: "boom",
		});
	});

	test("a quiet task and a task still running notify nobody", () => {
		expect(
			taskNotification("Ana", { id: "t", state: "done", result: "nothing", outcome: "quiet" }),
		).toBeNull();
		expect(taskNotification("Ana", { id: "t", state: "running" })).toBeNull();
	});
});

describe("the limits of an automation need the start_gate capability", () => {
	test("read from info.caps", () => {
		expect(hasStartGate(["crew", START_GATE_CAP])).toBe(true);
		expect(hasStartGate(["crew"])).toBe(false);
		expect(hasStartGate(undefined)).toBe(false);
	});
});
