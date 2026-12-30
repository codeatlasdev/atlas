// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { parseTasks } from "#lib/crew/wire.ts";
import { projectRows } from "./rows.ts";

// hostd says seconds, `parseTasks` hands the app milliseconds: the page's ages and "done today" are read from those.
test("a task's age and the day it ended are the ones hostd said", () => {
	const today = Date.UTC(2026, 0, 2);
	const sec = today / 1000;
	const tasks = parseTasks([
		{
			id: "run",
			ts: sec + 10,
			started_at: sec + 60,
			state: "running",
			prompt: "cart tests",
			source: "desktop",
		},
		{ id: "new", ts: sec, finished_at: sec + 30, state: "done", prompt: "meta tags", source: "desktop" },
		{
			id: "old",
			ts: sec - 90_000,
			finished_at: sec - 86_400,
			state: "done",
			prompt: "last week",
			source: "desktop",
		},
	]);
	const crewmate = { id: "z", name: "Zoro", role: "", state: "working", running_task: { id: "run" } };
	const rows = projectRows(
		[],
		[],
		[{ hostKey: "ssh:box", hostName: "box", crewmate, tasks }],
		today,
		() => "",
	);
	expect(rows.working.map((r) => [r.title, r.since])).toEqual([["cart tests", today + 60_000]]);
	expect(rows.done.map((r) => r.title)).toEqual(["meta tags"]);
});
