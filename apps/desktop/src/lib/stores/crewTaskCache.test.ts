// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Switching between crewmates blanked the chat and showed a loading state until hostd answered `crewmate_tasks`, every
// time, also for a crewmate opened a second ago. A crewmate's conversation now shows at once from what the desktop last
// read of it, and hostd's answer replaces it when it arrives. Only the Tauri boundary is fake; each `crewmate_tasks`
// waits for the test to answer it.
const KEY = "ssh:atlas-crew@box";
const row = (id: string, name: string) => ({
	id,
	name,
	role: "",
	agent: "claude",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
});
const task = (id: string, prompt: string) => ({
	id,
	ts: 1_700_000_000,
	source: "desktop",
	prompt,
	state: "done",
});
let reads: { id: string; resolve: (v: unknown) => void }[] = [];

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd !== "host_call") return undefined;
		if (a.cmd === "crewmate_tasks") {
			const { promise, resolve } = Promise.withResolvers<unknown>();
			reads.push({ id: a.args.id as string, resolve });
			return promise;
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// Imported after the mocks above: the store reads the Tauri modules when it loads.
await (await import("../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("./crew.svelte.ts");
const { until } = await import("../../../test/until.ts");

afterEach(() => {
	crew.dispose();
	crew.selected = null;
	crew.tasks = [];
	reads = [];
});

/** Open `id` and answer its read with `tasks`. */
async function open(id: string, tasks: unknown[]) {
	const before = reads.length;
	const p = crew.select(KEY, id);
	await until(() => reads.length === before + 1, `the tasks of ${id} are asked`);
	return { p, answer: () => reads[before].resolve({ tasks }) };
}

test("going back to a crewmate shows its conversation at once, then what hostd answers", async () => {
	crew.servers = [{ key: KEY, name: "box", crewmates: [row("a", "Ana"), row("b", "Bo")], ok: true }];
	const a = await open("a", [task("t1", "fix the build")]);
	a.answer();
	await a.p;
	const b = await open("b", [task("t2", "review the PR")]);
	// Bo was never read: nothing of Ana's shows under his name while his own tasks load.
	expect(crew.tasks).toEqual([]);
	b.answer();
	await b.p;

	const back = await open("a", [task("t1", "fix the build"), task("t3", "and the tests")]);
	// hostd has not answered yet: Ana's conversation is already there.
	expect(crew.tasks.map((t) => t.prompt)).toEqual(["fix the build"]);
	back.answer();
	await back.p;
	expect(crew.tasks.map((t) => t.prompt)).toEqual(["fix the build", "and the tests"]);
});

test("a hover reads a crewmate ahead, so its first open is already filled", async () => {
	crew.servers = [{ key: KEY, name: "box", crewmates: [row("a", "Ana")], ok: true }];
	void crew.prefetchTasks(KEY, "a");
	await until(() => reads.length === 1, "the hover asks for the tasks");
	reads[0].resolve({ tasks: [task("t1", "fix the build")] });
	await until(() => crew.hasCachedTasks(KEY, "a"), "the answer is kept");

	const opened = await open("a", [task("t1", "fix the build")]);
	expect(crew.tasks.map((t) => t.prompt)).toEqual(["fix the build"]);
	opened.answer();
	await opened.p;
});
