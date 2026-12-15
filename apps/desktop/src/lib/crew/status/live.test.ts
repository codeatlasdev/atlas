// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { liveOf } from "./live.ts";

const row = (o) => ({ callId: "c", tool: "Read", status: "ok", startedAt: 1000, ...o });
const crewmate = { running_task: { id: "t1" } };

test("a call in the middle is the step it is on, and it is activity by itself", () => {
	const runs = {
		t1: { rows: [row({ status: "ok" }), row({ status: "running", tool: "bash", summary: "git status" })] },
	};
	expect(liveOf(runs, crewmate)).toEqual({ step: "bash git status" });
});

test("between calls the clock is the end of the latest one, not its start", () => {
	const runs = {
		t1: { rows: [row({ startedAt: 1000, durationMs: 500 }), row({ startedAt: 2000, durationMs: 3000 })] },
	};
	expect(liveOf(runs, crewmate)).toEqual({ activityAt: 5000 });
});

test("no run yet, or no running task, says nothing", () => {
	expect(liveOf({}, crewmate)).toEqual({});
	expect(liveOf({ t1: { rows: [] } }, {})).toEqual({});
	expect(liveOf({ t1: { rows: [] } }, crewmate)).toEqual({});
});
