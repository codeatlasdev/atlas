// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";

// Seen in the real app: a crew server was killed in the middle of a task. The task went on and ended; the screen went on
// saying "Working", because its end was pushed while nobody was connected and nothing read again. Only Tauri is fake.
const snapshot = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../testdata/crew/crew_sync_snapshot.json"), "utf8"),
);
const KEY = "iroh:box";
let state = "running";
let off = false;
let caps = ["crew_sync"];
const heard = {};
const row = () => ({ id: "c1", name: "Keep", role: "", agent: "claude", state: "idle", queued: 0 });
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		if (cmd === "crew_servers_list") return [{ host: "box", name: "Box", transport: "iroh" }];
		if (cmd !== "host_call" || a.args.host !== KEY) return {};
		if (a.cmd === "info") return { version: "1.5.0", caps };
		if (off) throw { code: "hostd.part_off", args: { part: "crew" }, message: "crew is off" };
		if (a.cmd === "crew_sync") return snapshot;
		if (a.cmd === "crewmate_list") return { crewmates: [row()], paused: false };
		if (a.cmd === "crewmate_tasks")
			return { tasks: [{ id: "t1", ts: 1_700_000_000, source: "desktop", prompt: "go", state }] };
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, f) => ((heard[name] = f), () => {}),
}));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { crew } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");
const { flushSync, mount, unmount } = await import("svelte");
const { default: ServerStatus } = await import("#lib/crew/workspace/ServerStatus.svelte");

const server = () => crew.servers.find((h) => h.key === KEY);
afterEach(() => crew.dispose());

/** The app with the crewmate open and its task running. */
async function open() {
	state = "running";
	off = false;
	await crew.init();
	await until(() => server()?.conn === "ok", "the server answers");
	// The first reads are over: none of them may be what brings the end.
	if (caps.length) await until(() => server().syncCursor !== undefined, "the first cursor");
	await Bun.sleep(20);
	crew.selected = { hostKey: KEY, crewmateId: "c1" };
	await crew.loadTasks();
	expect(crew.tasks[0].state).toBe("running");
}

for (const [name, list] of [
	["with a cursor", ["crew_sync"]],
	["of before the cursor", []],
])
	test(`a task that ended while its server (${name}) was away is shown ended once it is back`, async () => {
		caps = list;
		await open();
		state = "done";
		heard["host://reconnected"]({ payload: { host: KEY } });
		await until(() => crew.tasks[0].state === "done", "the task's end");
	});

test("a server that answers with its crew off says that, and is read again when hostd says it is back", async () => {
	caps = ["crew_sync"];
	await open();
	off = true;
	heard["host://event"]({ payload: { ev: "hostd_health", host: KEY } });
	await until(() => server().ok === false, "the refusal");
	const app = flushSync(() => mount(ServerStatus, { target: document.body, props: { server: server() } }));
	expect(document.body.textContent).toContain("Crew is off");
	expect(document.body.textContent).not.toContain("Can't reach");
	unmount(app);
	off = false;
	state = "done";
	heard["host://event"]({ payload: { ev: "hostd_health", host: KEY } });
	await until(() => server().ok && crew.tasks[0].state === "done", "the task's end");
	expect(server().error).toBeUndefined();
});
