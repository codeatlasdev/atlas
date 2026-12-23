// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { START_GATE_CAP, hasStartGate } from "./startGate.ts";
import { approvalNotification, noticeSound, taskNotification } from "./notify.ts";

// A quiet run (#690) tells nobody: the desktop's own system notification included.
describe("the notification of a finished task", () => {
	test("a done task says its result, a failed one its error", () => {
		expect(taskNotification("Ana", { id: "t", state: "done", result: "All  good\nnow" })).toEqual({
			title: "Ana finished a task",
			body: "All good now",
			kind: "done",
		});
		expect(taskNotification("Ana", { id: "t", state: "failed", error: "boom" })).toEqual({
			title: "Ana: task failed",
			body: "boom",
			kind: "failed",
		});
	});

	// #1229: the cause and the step, not only the engine's error text.
	test("a failed task with a cause says why and where it stopped, and keeps the error", () => {
		const note = taskNotification("Ana", {
			id: "t",
			state: "failed",
			error: "boom",
			ended_because: { class: "wall_time", detail: "30", stopped_at: "Update the changelog", item: 3, of: 5 },
		});
		expect(note?.body).toBe("It hit the 30 minute limit.\nStopped at: Update the changelog (3 of 5)\nboom");
	});

	// Regression (dogfood B9): the preview of a reply ate what was inside backticks, so a sentence lost its subject.
	test("a reply's markdown marks go but the text of a code span stays", () => {
		const body = taskNotification("Ana", {
			id: "t",
			state: "done",
			result: "## O que mudou\n\nRemovi `legacy_mode` de **config.ts**.",
		}).body;
		expect(body).toBe("O que mudou · Removi legacy_mode de config.ts.");
	});

	test("a quiet task and a task still running notify nobody", () => {
		expect(
			taskNotification("Ana", { id: "t", state: "done", result: "nothing", outcome: "quiet" }),
		).toBeNull();
		expect(taskNotification("Ana", { id: "t", state: "running" })).toBeNull();
	});
});

describe("what a notification says without a reply or an error", () => {
	test("a task with no text still says what happened, in words, never the raw state", () => {
		expect(taskNotification("Ana", { id: "t", state: "done" })?.body).toBe("Task done");
		expect(taskNotification("Ana", { id: "t", state: "failed" })?.body).toBe("Task failed");
		expect(taskNotification(undefined, { id: "t", state: "failed" })?.title).toBe("Crewmate: task failed");
	});

	test("a held call names the tool, or says it is a tool", () => {
		expect(approvalNotification("Ana", "Bash")).toEqual({
			title: "Ana needs you",
			body: "Wants to run Bash",
			kind: "needs_you",
		});
		expect(approvalNotification("Ana", undefined).body).toBe("Wants to run a tool");
	});
});

// One sound per event: the system sound steps aside exactly when the Crew chime of Settings plays the event.
describe("the system sound of a notification", () => {
	test("is off when the Settings switch is off", () => {
		for (const k of ["done", "failed", "needs_you"] as const)
			expect(noticeSound(false, "off", k)).toBe(false);
	});
	test("plays for every event when the Crew chime is off", () => {
		for (const k of ["done", "failed", "needs_you"] as const) expect(noticeSound(true, "off", k)).toBe(true);
	});
	test("leaves done and needs-you to the chime 'all', and keeps failed (no chime for it)", () => {
		expect(noticeSound(true, "all", "done")).toBe(false);
		expect(noticeSound(true, "all", "needs_you")).toBe(false);
		expect(noticeSound(true, "all", "failed")).toBe(true);
	});
	test("leaves only needs-you to the chime 'needs_you'", () => {
		expect(noticeSound(true, "needs_you", "needs_you")).toBe(false);
		expect(noticeSound(true, "needs_you", "done")).toBe(true);
	});
});

describe("the limits of an automation need the start_gate capability", () => {
	test("read from info.caps", () => {
		expect(hasStartGate(["crew", START_GATE_CAP])).toBe(true);
		expect(hasStartGate(["crew"])).toBe(false);
		expect(hasStartGate(undefined)).toBe(false);
	});
});
