// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { liveOf } from "./live.ts";

const row = (o) => ({ kind: "tool", callId: "c", tool: "Read", status: "ok", startedAt: 1000, ...o });
const runsOf = (...items) => new Map([["t1", { items }]]);
const crewmate = { running_task: { id: "t1" } };

test("a call in the middle is the step it is on, and it is activity by itself", () => {
	const runs = runsOf(row({ status: "ok" }), row({ status: "running", tool: "bash", summary: "git status" }));
	expect(liveOf(runs, crewmate)).toEqual({ step: "bash git status" });
});

test("between calls the clock is the end of the latest one, not its start", () => {
	const runs = runsOf(row({ startedAt: 1000, ms: 500 }), row({ startedAt: 2000, ms: 3000 }));
	expect(liveOf(runs, crewmate)).toEqual({ activityAt: 5000 });
});

test("no run yet, or no running task, says nothing", () => {
	expect(liveOf(new Map(), crewmate)).toEqual({});
	expect(liveOf(runsOf(), {})).toEqual({});
	expect(liveOf(runsOf(), crewmate)).toEqual({});
});
