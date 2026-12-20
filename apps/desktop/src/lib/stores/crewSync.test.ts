// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeAll, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";

// The desktop's crew store against a crew server that keeps a cursor (`crew_sync`, `crew_stream`, R12 #709): the first
// cursor is taken before the lists are read, a push of a task asks what changed instead of reading every crewmate and
// every task again, a snapshot reads everything as before, and the reply as it is written grows from `crew_text` pushes
// and is read back when one skipped. Only the Tauri boundary is fake: its answers are the fixtures hostd's own
// serializer wrote (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::stream_sync).
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../testdata/crew", name), "utf8"));
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd);
let syncAnswer = () => fixture("crew_sync_unchanged.json");
let textSince = () => fixture("crew_text_since.json");

const row = (state: string) => ({
	id: "crewmate-1",
	name: "Pat",
	role: "",
	agent: "claude",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
	last: { text: "old", state, ts: 1 },
});
let tasksState = "running";
const task = (state: string) => ({ id: "task-1", ts: 1_700_000_000, source: "desktop", prompt: "go", state });

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list") return [{ host: "new", name: "New" }];
		if (cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.args.host !== "ssh:new") return {};
		switch (a.cmd) {
			case "info":
				return { version: "1.5.0", caps: ["crew_run_events", "crew_stream", "crew_sync"] };
			case "crew_sync":
				// The first call, with no cursor, is the snapshot that hands one out.
				return a.args.since === undefined ? fixture("crew_sync_snapshot.json") : syncAnswer();
			case "crewmate_list":
				return { crewmates: [row("running")], paused: false };
			case "crewmate_tasks":
				return { tasks: [task(tasksState)] };
			case "crew_text_since":
				return textSince();
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { until } = await import("../../../test/until.ts");

const server = () => crew.servers.find((h) => h.key === "ssh:new");
/** The numbered, slim `crewmate_task` push as hostd's serializer writes it, with the task in `state`. */
const slim = (state: string) => {
	const e = fixture("crewmate_task_slim_event.json");
	return { ...e, task: { ...e.task, state } };
};

beforeAll(async () => {
	await crew.init();
	await until(() => server().syncCursor !== undefined, "the first cursor is taken");
	await until(() => server().crewmates.length === 1, "the list is read after the cursor");
});

describe("the cursor", () => {
	test("is taken before the lists are read, and the capabilities say the server keeps one", () => {
		expect(server().syncCap).toBe(true);
		expect(server().streamCap).toBe(true);
		expect(server().syncCursor).toBe(fixture("crew_sync_snapshot.json").cursor);
		const order = calls.map((c) => c.cmd);
		const firstSync = order.indexOf("crew_sync");
		expect(firstSync).toBeGreaterThanOrEqual(0);
		// The list that follows the cursor is the one the delta is applied to.
		expect(order.indexOf("crewmate_list", firstSync)).toBeGreaterThan(firstSync);
	});
});

describe("a task push", () => {
	test("asks what changed after the cursor, and does not read every crewmate and every task again", async () => {
		calls.length = 0;
		syncAnswer = () => fixture("crew_sync_delta.json");
		await crew["onHostEvent"](slim("done"));
		await until(() => sent("crew_sync").length > 0, "crew_sync is asked");
		await until(() => server().crewmates[0].last?.state === "done", "the changed row replaces the held one");
		const ask = sent("crew_sync")[0].args;
		expect(ask.since).toBe(fixture("crew_sync_snapshot.json").cursor);
		expect(sent("crewmate_list")).toHaveLength(0);
		expect(sent("crewmate_tasks")).toHaveLength(0);
		expect(server().syncCursor).toBe(fixture("crew_sync_delta.json").cursor);
	});

	test("for the crewmate whose chat is open, the changed task comes whole and replaces the held one", async () => {
		crew.selected = { hostKey: "ssh:new", crewmateId: "crewmate-1" };
		crew.tasks = [{ ...task("running"), ts: 1_700_000_000_000 }];
		calls.length = 0;
		await crew["onHostEvent"](slim("done"));
		await until(() => sent("crew_sync").length > 0, "crew_sync is asked");
		expect(sent("crew_sync")[0].args.watch).toEqual(["crewmate-1"]);
		await until(() => crew.tasks[0].state === "done", "the task is replaced");
		expect(crew.tasks).toHaveLength(1);
		expect(sent("crewmate_tasks")).toHaveLength(0);
		crew.selected = null;
	});

	test("for a crewmate kept to open at once but not open, the changed task updates what reopening shows", async () => {
		// Open crewmate-1, leave it for another: its conversation is kept as it was (the task still running).
		crew.selected = { hostKey: "ssh:new", crewmateId: "crewmate-1" };
		crew.tasks = [{ ...task("running"), ts: 1_700_000_000_000 }];
		crew.selected = { hostKey: "ssh:new", crewmateId: "crewmate-1" };
		await crew.select("ssh:new", "crewmate-2");
		expect(crew.hasCachedTasks("ssh:new", "crewmate-1")).toBe(true);
		// An earlier test already moved the cursor to the delta's: start from the snapshot's, so the wait below is real.
		server().syncCursor = fixture("crew_sync_snapshot.json").cursor;
		calls.length = 0;
		syncAnswer = () => fixture("crew_sync_delta.json");
		await crew["onHostEvent"](slim("done"));
		await until(() => sent("crew_sync").length > 0, "crew_sync is asked");
		await until(() => server().syncCursor === fixture("crew_sync_delta.json").cursor, "the delta is applied");
		// Reopening shows the task as hostd last said, before its own read answers.
		tasksState = "done";
		const reopened = crew.select("ssh:new", "crewmate-1");
		expect(crew.tasks.map((t) => t.state)).toEqual(["done"]);
		await reopened;
		crew.selected = null;
	});

	test("a snapshot (hostd restarted) reads everything as before, from the new cursor", async () => {
		calls.length = 0;
		syncAnswer = () => ({ state: "snapshot", reason: "epoch", cursor: "e2.0" });
		await crew["onHostEvent"](slim("running"));
		await until(() => sent("crewmate_list").length > 0, "the list is read again");
		expect(server().syncCursor).toBe("e2.0");
	});

	test("two pushes that arrive while one is being answered are one more question, not two", async () => {
		calls.length = 0;
		syncAnswer = () => ({ state: "unchanged", cursor: "e2.0" });
		await Promise.all([
			crew["onHostEvent"](slim("running")),
			crew["onHostEvent"](slim("running")),
			crew["onHostEvent"](slim("running")),
		]);
		await until(() => sent("crew_sync").length >= 1, "asked");
		await new Promise((r) => setTimeout(r, 50));
		expect(sent("crew_sync").length).toBeLessThanOrEqual(2);
	});
});

describe("the reply as it is written", () => {
	const chunks = fixture("crew_text_chunks.json");

	test("grows from the pushes, and goes when the run settles", async () => {
		for (const c of chunks.slice(0, 2)) await crew["onHostEvent"](c);
		expect(crew.texts["task-1"].messages[0].text).toBe("Looking at the failing tests, ");
		await crew["onHostEvent"]({
			ev: "crew_run",
			crewmate_id: "crewmate-1",
			task_id: "task-1",
			seq: 1,
			ts: 1,
			event: { type: "phase", phase: "done" },
		});
		expect(crew.texts["task-1"]).toBeUndefined();
	});

	test("stays on screen until the settled task is merged, then goes with it (AGUI F4: no flicker at the end)", async () => {
		crew.selected = { hostKey: "ssh:new", crewmateId: "crewmate-1" };
		crew.tasks = [{ ...task("running"), ts: 1_700_000_000_000 }];
		for (const c of chunks.slice(0, 2)) await crew["onHostEvent"](c);
		const settled = {
			ev: "crew_run",
			crewmate_id: "crewmate-1",
			task_id: "task-1",
			seq: 7,
			ts: 1,
			event: { type: "phase", phase: "done" },
		};
		await crew["onHostEvent"](settled);
		// The run says done, the task is still read as running: the text is all the thread has to show.
		expect(crew.texts["task-1"].messages[0].text).toBe("Looking at the failing tests, ");
		// The settled task arrives: the reply replaces the text in the one write.
		tasksState = "done";
		await crew.loadTasks();
		expect(crew.tasks[0].state).toBe("done");
		expect(crew.texts["task-1"]).toBeUndefined();
		tasksState = "running";
		crew.selected = null;
		crew.tasks = [];
	});

	test("a chunk that skips reads what hostd holds from where the desktop is", async () => {
		calls.length = 0;
		await crew["onHostEvent"](chunks[0]);
		await crew["onHostEvent"](chunks[2]);
		await until(() => sent("crew_text_since").length > 0, "the rest is read back");
		const ask = sent("crew_text_since")[0].args;
		expect(ask.message).toBe("message-1");
		expect(ask.offset).toBe(14);
		await until(() => crew.texts["task-1"].messages[0].id === "message-1", "applied");
	});
});
