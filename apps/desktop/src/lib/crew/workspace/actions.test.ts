// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { afterAll, afterEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const saved = Object.getOwnPropertyDescriptor(globalThis, "$state");
Object.defineProperty(globalThis, "$state", { value: (v) => v, configurable: true, writable: true });
afterAll(() => {
	if (saved) Object.defineProperty(globalThis, "$state", saved);
	else delete globalThis.$state;
});

// `crew` is a singleton every later file in the run shares: what a test swaps on it goes back when the test ends (#857).
afterEach(() => mock.restore());

const { ask } = await import("#lib/stores/ask.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { handleContextAction, handleGroupProjects } = await import("./actions.svelte.ts");

// Regression: 1.5.0-alpha.27 (#671). The delete question was `confirm()`, which the dialog plugin rewires to a
// command the capability refuses; the refusal made `confirm()` return a truthy Promise, so the crewmate was deleted
// without anyone being asked. The question is the app's own dialog now, and "no" must delete nothing.
test("deleting a crewmate from the list asks in the app first and deletes nothing on no", async () => {
	const deleted = [];
	spyOn(crew, "deleteCrewmate").mockImplementation(async (host, id) => void deleted.push([host, id]));
	const pending = handleContextAction("h1", "c1", "delete");
	await Promise.resolve();
	expect(ask.current, "the question is open and nothing is deleted yet").not.toBeNull();
	expect(ask.current.destructive).toBe(true);
	expect(deleted).toEqual([]);
	ask.current.resolve(false);
	await pending;
	expect(deleted).toEqual([]);

	const again = handleContextAction("h1", "c1", "delete");
	await Promise.resolve();
	ask.current.resolve(true);
	await again;
	expect(deleted).toEqual([["h1", "c1"]]);
});

// #685: archiving asks first (it cancels the running task and refuses new ones); pausing, resuming and restoring are
// one click and send their action with the crewmate's server and id.
test("archive asks in the app first and sends nothing on no; pause, resume and restore do not ask", async () => {
	const sent = [];
	spyOn(crew, "setStatus").mockImplementation(async (host, id, action) => void sent.push([host, id, action]));
	const pending = handleContextAction("h1", "c1", "archive");
	await Promise.resolve();
	expect(ask.current, "the question is open").not.toBeNull();
	expect(ask.current.destructive).toBe(true);
	ask.current.resolve(false);
	await pending;
	expect(sent).toEqual([]);

	const again = handleContextAction("h1", "c1", "archive");
	await Promise.resolve();
	ask.current.resolve(true);
	await again;
	expect(sent).toEqual([["h1", "c1", "archive"]]);

	const asked = ask.current;
	for (const action of ["pause", "resume", "restore"]) await handleContextAction("h2", "c2", action);
	expect(ask.current, "no new question was opened").toBe(asked);
	expect(sent.slice(1)).toEqual([
		["h2", "c2", "pause"],
		["h2", "c2", "resume"],
		["h2", "c2", "restore"],
	]);
});

test("a refusal of the crew server is said, not thrown", async () => {
	spyOn(crew, "setStatus").mockRejectedValue(new Error("crewmate c1 is archived"));
	await handleContextAction("h1", "c1", "pause");
});

// #806: the pencil of a group's header asks for the repositories with the current ones filled in, sends what was
// typed to the group's own server, and leaving the question sends nothing.
test("editing a group's repositories asks with the current list and sends the typed one", async () => {
	const sent = [];
	spyOn(crew, "groupProjects").mockImplementation(() => ["https://github.com/acme/alpha"]);
	spyOn(crew, "setGroupProjects").mockImplementation(
		async (host, id, projects) => void sent.push([host, id, projects]),
	);
	const pending = handleGroupProjects("h1", "g1", "Alpha");
	await Promise.resolve();
	expect(ask.current.input).toBe("https://github.com/acme/alpha");
	ask.current.resolve(null);
	await pending;
	expect(sent).toEqual([]);

	const again = handleGroupProjects("h1", "g1", "Alpha");
	await Promise.resolve();
	ask.current.resolve("https://github.com/acme/alpha git@github.com:acme/beta.git");
	await again;
	expect(sent).toEqual([["h1", "g1", ["https://github.com/acme/alpha", "git@github.com:acme/beta.git"]]]);

	const clear = handleGroupProjects("h1", "g1", "Alpha");
	await Promise.resolve();
	ask.current.resolve("-");
	await clear;
	expect(sent[1]).toEqual(["h1", "g1", []]);
});
