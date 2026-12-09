// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: Atlas Desktop reads `crew_sync` (R12 #709) exactly as hostd's own serializer writes it. The fixtures are
// produced by Rust (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::stream_sync), never by hand.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { hasSync, mergeRows, mergeTasks, parseSync, SYNC_CAP } from "./syncMerge.ts";

const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../mobile/test/fixtures", name), "utf8"));

describe("the capability", () => {
	test("is read from info.caps, and only as a list entry", () => {
		expect(SYNC_CAP).toBe("crew_sync");
		expect(hasSync(["crew_stream", "crew_sync"])).toBe(true);
		expect(hasSync(["crew_stream"])).toBe(false);
		expect(hasSync(undefined)).toBe(false);
	});
});

describe("the three answers", () => {
	test("a snapshot hands out a cursor and says why it is one", () => {
		const r = parseSync(fixture("crew_sync_snapshot.json"));
		expect(r.state).toBe("snapshot");
		expect(r.reason).toBe("first");
		expect(r.cursor).toMatch(/^e1\.\d+$/);
	});

	test("unchanged is the cursor and nothing else", () => {
		const r = parseSync(fixture("crew_sync_unchanged.json"));
		expect(r).toEqual({ state: "unchanged", cursor: fixture("crew_sync_unchanged.json").cursor });
	});

	test("a delta names the changed rows, the tasks it carries whole and the crewmates whose tasks changed", () => {
		const r = parseSync(fixture("crew_sync_delta.json"));
		expect(r.state).toBe("delta");
		expect(r.crewmates.map((c) => c.id)).toEqual(["crewmate-1"]);
		expect(r.crewmates[0].last.state).toBe("done");
		expect(r.tasks.map((t) => [t.crewmate_id, t.task.id, t.task.state])).toEqual([
			["crewmate-1", "task-1", "done"],
		]);
		expect(r.tasks_changed).toEqual([]);
		expect(r.removed).toEqual([]);
		expect(r.more).toBe(false);
	});

	test("a state this build does not know, or a reply with no cursor, is not one", () => {
		expect(parseSync({ state: "rebased", cursor: "e.1" })).toBeNull();
		expect(parseSync({ state: "unchanged" })).toBeNull();
		expect(parseSync(null)).toBeNull();
	});
});

describe("applying a delta", () => {
	const delta = parseSync(fixture("crew_sync_delta.json"));

	test("a changed row replaces its crewmate, a new one is added and a removed one goes", () => {
		const rows = [
			{ id: "crewmate-1", name: "old" },
			{ id: "crewmate-2", name: "other" },
		];
		const merged = mergeRows(
			rows,
			[
				{ id: "crewmate-1", name: "new" },
				{ id: "crewmate-3", name: "added" },
			],
			["crewmate-2"],
		);
		expect(merged.map((r) => [r.id, r.name])).toEqual([
			["crewmate-1", "new"],
			["crewmate-3", "added"],
		]);
		expect(mergeRows(rows, [], [])).toEqual(rows);
	});

	test("a changed task replaces its own and a new one lands where its creation puts it", () => {
		const held = [
			{ id: "c", ts: 300 },
			{ id: "b", ts: 200, state: "running" },
			{ id: "a", ts: 100 },
		];
		const merged = mergeTasks(held, [
			{ id: "b", ts: 200, state: "done" },
			{ id: "d", ts: 250 },
			{ id: "e", ts: 50 },
			{ id: "f", ts: 400 },
		]);
		expect(merged.map((t) => t.id)).toEqual(["f", "c", "d", "b", "a", "e"]);
		expect(merged.find((t) => t.id === "b").state).toBe("done");
	});

	test("the same page twice changes nothing the second time", () => {
		const rows = mergeRows([], delta.crewmates, delta.removed);
		expect(mergeRows(rows, delta.crewmates, delta.removed)).toEqual(rows);
		const tasks = mergeTasks(
			[],
			delta.tasks.map((t) => t.task),
		);
		expect(
			mergeTasks(
				tasks,
				delta.tasks.map((t) => t.task),
			),
		).toEqual(tasks);
	});
});
