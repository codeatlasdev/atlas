// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { endOfLast, faceStateOf, reactionTo, toolRunningIn } from "./life.ts";

const last = (state: string, ts = 100) => ({ text: "", state, ts });
const live = { watching: true, celebrations: true };

describe("endOfLast: the same task going from unfinished to over", () => {
	test("running to done and running to failed are the ends", () => {
		expect(endOfLast(last("running"), last("done"))).toBe("done");
		expect(endOfLast(last("running"), last("failed"))).toBe("failed");
		expect(endOfLast(last("waiting_action"), last("done"))).toBe("done");
	});

	test("a task that was already over, or another task, or a cancel is no news", () => {
		expect(endOfLast(last("done"), last("done"))).toBeNull();
		expect(endOfLast(last("failed"), last("done"))).toBeNull();
		expect(endOfLast(last("running", 100), last("done", 200))).toBeNull();
		expect(endOfLast(last("running"), last("cancelled"))).toBeNull();
		expect(endOfLast(last("running"), last("running"))).toBeNull();
	});

	test("a crewmate with no task before or after has nothing to end", () => {
		expect(endOfLast(undefined, last("done"))).toBeNull();
		expect(endOfLast(last("running"), undefined)).toBeNull();
	});
});

describe("reactionTo: what an ended task makes the crewmate do", () => {
	test("a task that ends well in front of the app is a celebration, a failed one is sheepish", () => {
		expect(reactionTo({ last: last("running") }, { last: last("done") }, live)).toBe("celebrate");
		expect(reactionTo({ last: last("running") }, { last: last("failed") }, live)).toBe("sheepish");
	});

	test("never when the crewmate arrives with the list: the task was over before the app looked", () => {
		expect(reactionTo(undefined, { last: last("done") }, live)).toBeNull();
		expect(reactionTo(undefined, { last: last("failed") }, live)).toBeNull();
	});

	test("never for an old task that is still the last one", () => {
		expect(reactionTo({ last: last("done") }, { last: last("done") }, live)).toBeNull();
	});

	test("never when nobody was watching (the window rests or is hidden)", () => {
		const away = { ...live, watching: false };
		expect(reactionTo({ last: last("running") }, { last: last("done") }, away)).toBeNull();
		expect(reactionTo({ last: last("running") }, { last: last("failed") }, away)).toBeNull();
	});

	test("the Celebrations switch silences the celebration but not the failure", () => {
		const off = { ...live, celebrations: false };
		expect(reactionTo({ last: last("running") }, { last: last("done") }, off)).toBeNull();
		expect(reactionTo({ last: last("running") }, { last: last("failed") }, off)).toBe("sheepish");
	});
});

describe("faceStateOf: which face from presence, the run and the latest outcome", () => {
	const idle = { offline: false, state: "idle" };

	test("working with no call in flight thinks; with a call in flight, or no run events known, it works", () => {
		expect(faceStateOf({ ...idle, state: "working", toolRunning: false })).toBe("thinking");
		expect(faceStateOf({ ...idle, state: "working", toolRunning: true })).toBe("working");
		expect(faceStateOf({ ...idle, state: "working", toolRunning: undefined })).toBe("working");
	});

	test("a message on its way is work, and thinks only once the run says no call is in flight", () => {
		expect(faceStateOf({ ...idle, sending: true })).toBe("working");
		expect(faceStateOf({ ...idle, sending: true, toolRunning: false })).toBe("thinking");
	});

	test("offline and needing you win over everything", () => {
		expect(faceStateOf({ offline: true, state: "working", toolRunning: false, sheepish: true })).toBe(
			"offline",
		);
		expect(faceStateOf({ ...idle, state: "needs_you", toolRunning: false, sheepish: true })).toBe(
			"needs_you",
		);
	});

	test("a failure shows only while at rest: new work takes the face back at once", () => {
		expect(faceStateOf({ ...idle, sheepish: true })).toBe("failed");
		expect(faceStateOf({ ...idle, state: "working", sheepish: true, toolRunning: true })).toBe("working");
		expect(faceStateOf({ ...idle, sheepish: false })).toBe("idle");
	});

	test("a state a newer crew server added rests like an idle one", () => {
		expect(faceStateOf({ ...idle, state: "unknown" })).toBe("idle");
	});
});

describe("toolRunningIn", () => {
	const row = (status: string) => ({ kind: "tool", status, tool: "Bash", startedAt: 1 });
	test("unknown without a run, false between calls, true during one", () => {
		expect(toolRunningIn(undefined)).toBeUndefined();
		expect(toolRunningIn({ items: [] })).toBe(false);
		expect(toolRunningIn({ items: [row("ok")] })).toBe(false);
		expect(toolRunningIn({ items: [row("ok"), row("running")] })).toBe(true);
	});
});
