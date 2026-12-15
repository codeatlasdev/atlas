// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { HostError } from "../hostMessages.ts";

// The first minutes of the crew workspace, against a crew server whose tunnel is still coming up. The maintainer's
// complaint: the sidebar said "Can't reach" and waited for a click on Try again on a server that was only connecting.
// The store says what the server is doing (`conn`), listens before it reads (a push from a server that already
// answered must not be dropped while another is slow), reads a failed server again by itself, and when the window
// comes back to the front or the network returns. Only the Tauri boundary is fake.
const KEY = "ssh:atlas-crew@box";
const row = {
	id: "c1",
	name: "Pat",
	role: "",
	agent: "claude",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
};
/** Each `crewmate_list` of the crew server waits here for the test to answer it. */
let reads: PromiseWithResolvers<unknown>[] = [];
let listeners: Record<string, (e: { payload: unknown }) => void> = {};
let taskReads: PromiseWithResolvers<unknown>[] = [];
let boardCalls: string[] = [];
let boardFail = new Set<string>();

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list") return [{ host: "atlas-crew@box", name: "box" }];
		if (cmd !== "host_call") return undefined;
		if (a.cmd === "crewmate_list" && a.args.host === KEY) {
			const r = Promise.withResolvers();
			reads.push(r);
			return r.promise;
		}
		if (a.cmd === "crewmate_list") return { crewmates: [], paused: false };
		if (a.cmd === "crewmate_tasks") {
			boardCalls.push(`${a.args.host ?? ""}/${a.args.id}`);
			if (boardFail.has(a.args.host ?? "")) throw new Error("box is down");
			if (a.args.limit === 100) {
				const r = Promise.withResolvers();
				taskReads.push(r);
				return r.promise;
			}
			return { tasks: [] };
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, fn: (e: { payload: unknown }) => void) => {
		listeners[name] = fn;
		return () => delete listeners[name];
	},
}));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");

const server = () => crew.servers.find((h) => h.key === KEY);
const connecting = () => new HostError({ code: "hostd.remote_connecting", args: { host: KEY } });

beforeEach(() => {
	localStorage.clear();
});
afterEach(() => {
	crew.dispose();
	reads = [];
	taskReads = [];
	listeners = {};
	boardCalls = [];
	boardFail = new Set();
});

test("a crew server is loading while its first read waits, and connecting once hostd says its tunnel is coming up", async () => {
	const init = crew.init();
	await until(() => reads.length === 1, "the first read of the server");
	// Nothing was answered yet: not "ok" in the sense that shows an empty crew, and not a failure either.
	expect(server().conn).toBe("loading");
	expect(crew.settled).toBe(false);

	reads[0].reject(connecting());
	await init;
	expect(server().conn).toBe("connecting");
	expect(server().ok).toBe(false);
	expect(server().retryAt).toBeGreaterThan(Date.now());
	// Connecting is not a "can't reach": the sidebar says so and retries on its own.
	expect(crew.settled).toBe(true);
});

test("any other failure is unreachable, with the reason; an answer makes it ok again", async () => {
	const init = crew.init();
	await until(() => reads.length === 1, "the first read");
	reads[0].reject(new Error("Permission denied (publickey)"));
	await init;
	expect(server().conn).toBe("unreachable");
	expect(server().error).toContain("Permission denied");

	const retry = crew.retryServer(KEY);
	await until(() => reads.length === 2, "the retry reads the list");
	// The button shows it is working while the read waits.
	expect(server().retrying).toBe(true);
	reads[1].resolve({ crewmates: [row] });
	await retry;
	expect(server().conn).toBe("ok");
	expect(server().retrying).toBeFalsy();
	expect(server().retryAt).toBeUndefined();
});

test("the store listens before the first reads: a push is not lost while a slow server answers", async () => {
	const init = crew.init();
	await until(() => reads.length === 1, "the first read of the slow server");
	expect(typeof listeners["host://event"]).toBe("function");
	reads[0].resolve({ crewmates: [] });
	await init;
});

test("a failed server is read again when the window gets focus and when the network returns", async () => {
	const init = crew.init();
	await until(() => reads.length === 1, "the first read");
	reads[0].reject(new Error("timeout"));
	await init;

	window.dispatchEvent(new Event("focus"));
	await until(() => reads.length === 2, "the focus reads the failed server");
	reads[1].reject(new Error("timeout"));
	await until(() => server().conn === "unreachable" && !server().retrying, "the second failure settles");

	window.dispatchEvent(new Event("online"));
	await until(() => reads.length === 3, "coming back online reads it again");
	reads[2].resolve({ crewmates: [row] });
	await until(() => server().conn === "ok", "the server answers");

	// A healthy server is left alone by focus.
	window.dispatchEvent(new Event("focus"));
	// Every read goes through the same microtask queue: flush it well past one `await` chain of the store.
	for (let i = 0; i < 20; i++) await Promise.resolve();
	expect(reads).toHaveLength(3);
});

test("a conversation that cannot be read says so instead of looking empty, and Retry reads it again", async () => {
	crew.servers = [{ key: KEY, name: "box", crewmates: [{ ...row }], ok: true, conn: "ok" }];
	const open = crew.select(KEY, "c1");
	await until(() => taskReads.length === 1, "the first read of the tasks");
	taskReads[0].reject(new Error("box is down"));
	await open;
	expect(crew.tasksLoading).toBe(false);
	expect(crew.tasksError).toContain("box is down");
	expect(crew.tasks).toEqual([]);

	const retry = crew.retryTasks();
	await until(() => taskReads.length === 2, "Retry reads the tasks again");
	taskReads[1].resolve({ tasks: [] });
	await retry;
	expect(crew.tasksError).toBe("");
});

test("opening another crewmate clears the error of the one left", async () => {
	crew.servers = [
		{
			key: KEY,
			name: "box",
			crewmates: [{ ...row }, { ...row, id: "c2", name: "Bo" }],
			ok: true,
			conn: "ok",
		},
	];
	const open = crew.select(KEY, "c1");
	await until(() => taskReads.length === 1, "read of c1");
	taskReads[0].reject(new Error("boom"));
	await open;
	expect(crew.tasksError).not.toBe("");
	const next = crew.select(KEY, "c2");
	expect(crew.tasksError).toBe("");
	await until(() => taskReads.length === 2, "read of c2");
	taskReads[1].resolve({ tasks: [] });
	await next;
});

test("the board is read again on every mount, loads crewmates that appeared and names the server that failed", async () => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [{ ...row, id: "l1" }], ok: true, conn: "ok" },
		{ key: KEY, name: "box", crewmates: [{ ...row, id: "c1" }], ok: true, conn: "ok" },
	];
	await crew.loadBoardTasks();
	expect(boardCalls.sort()).toEqual(["/l1", `${KEY}/c1`]);
	expect(crew.boardLoading).toBe(false);
	expect(crew.boardErrors).toEqual([]);

	// Reopened: it asks again (it showed the cached cards meanwhile), and a crewmate that appeared is in it.
	boardCalls = [];
	crew.servers[1].crewmates = [
		{ ...row, id: "c1" },
		{ ...row, id: "c2" },
	];
	boardFail.add(KEY);
	const again = crew.loadBoardTasks();
	expect(crew.boardLoading).toBe(true);
	await again;
	expect(boardCalls.sort()).toEqual(["/l1", `${KEY}/c1`, `${KEY}/c2`]);
	// The server that failed is named once, with its reason; the one that answered is not.
	expect(crew.boardErrors).toEqual([{ hostKey: KEY, error: "box is down" }]);
	expect(crew.boardLoading).toBe(false);
});

test("the open crewmate is saved and comes back on the next launch once its server lists it", async () => {
	crew.servers = [{ key: KEY, name: "box", crewmates: [{ ...row }], ok: true, conn: "ok" }];
	const open = crew.select(KEY, "c1");
	await until(() => taskReads.length === 1, "read");
	taskReads[0].resolve({ tasks: [] });
	await open;

	// A new launch: nothing is open, and the server has not listed its crewmates yet.
	crew.dispose();
	crew.selected = null;
	crew.servers = [{ key: KEY, name: "box", crewmates: [], ok: false, conn: "connecting" }];
	await crew.restoreSelection();
	expect(crew.selected).toBeNull();
	// It lists them: the crewmate opens (not asked for again before that, and not given up on).
	crew.servers[0] = { ...crew.servers[0], crewmates: [{ ...row }], ok: true, conn: "ok" };
	const restored = crew.restoreSelection();
	await until(() => taskReads.length === 2, "the restored chat is read");
	taskReads[1].resolve({ tasks: [] });
	await restored;
	expect(crew.selected?.crewmateId).toBe("c1");
});

test("a saved crewmate that was deleted is not opened once every server answered, and a person's own choice is never replaced", async () => {
	crew.dispose();
	crew.selected = null;
	localStorage.setItem("crew:last-open", JSON.stringify({ hostKey: KEY, crewmateId: "gone" }));
	crew.servers = [{ key: KEY, name: "box", crewmates: [{ ...row }], ok: true, conn: "ok" }];
	await crew.restoreSelection();
	expect(crew.selected).toBeNull();

	crew.dispose();
	localStorage.setItem("crew:last-open", JSON.stringify({ hostKey: KEY, crewmateId: "c1" }));
	crew.selected = { hostKey: KEY, crewmateId: "other", hostName: "box" };
	await crew.restoreSelection();
	expect(crew.selected.crewmateId).toBe("other");
});
