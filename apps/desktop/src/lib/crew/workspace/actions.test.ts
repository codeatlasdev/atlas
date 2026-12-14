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
const { handleContextAction, handleGroupAction, handleGroupProjects } = await import("./actions.svelte.ts");
const { crewNav } = await import("./navigate.svelte.ts");
const { firstMate } = await import("./firstMate.svelte.ts");
const { toast } = await import("@codeatlasdev/ui");

/** A server with one crewmate that is working (or idle), so the menu's questions can tell. */
function serverWith(working: boolean, group?: string) {
	crew.servers = [
		{
			key: "h1",
			name: "box",
			ok: true,
			statusCap: true,
			crewmates: [
				{
					id: "c1",
					name: "Nami",
					role: "",
					agent: "omp",
					approval: "ask",
					state: working ? "working" : "idle",
					queued: 0,
					group,
					...(working ? { running_task: { id: "t1" } } : {}),
				},
			],
		},
	];
}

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

// F7: a refused delete (the crew server rejected it) was an unhandled promise rejection, the one menu action with no
// toast. It says which crewmate and why.
test("a refused delete is a toast that names the crewmate and says why", async () => {
	serverWith(false);
	spyOn(crew, "deleteCrewmate").mockRejectedValue(new Error("crewmate c1 still has a running task"));
	const errors = [];
	spyOn(toast, "error").mockImplementation((t) => void errors.push(t));
	const pending = handleContextAction("h1", "c1", "delete");
	await Promise.resolve();
	ask.current.resolve(true);
	await pending;
	expect(errors).toHaveLength(1);
	expect(errors[0]).toContain("Nami");
	expect(errors[0]).toContain("crewmate c1 still has a running task");
});

// Delete, archive and pause of a crewmate that is working cancel its task: the question says so.
test("deleting a crewmate that is working warns its task is cancelled; an idle one gets the plain question", async () => {
	serverWith(true);
	spyOn(crew, "deleteCrewmate").mockImplementation(async () => {});
	const pending = handleContextAction("h1", "c1", "delete");
	await Promise.resolve();
	expect(ask.current.title).toContain("running task is cancelled");
	ask.current.resolve(false);
	await pending;

	serverWith(false);
	const again = handleContextAction("h1", "c1", "delete");
	await Promise.resolve();
	expect(ask.current.title).not.toContain("cancelled");
	ask.current.resolve(false);
	await again;
});

test("pausing a crewmate that is working asks first; an idle one pauses at once", async () => {
	const sent = [];
	spyOn(crew, "setStatus").mockImplementation(async (h, id, a) => void sent.push([h, id, a]));
	serverWith(true);
	const pending = handleContextAction("h1", "c1", "pause");
	await Promise.resolve();
	expect(ask.current.title).toContain("running task is cancelled");
	ask.current.resolve(false);
	await pending;
	expect(sent).toEqual([]);

	serverWith(false);
	await handleContextAction("h1", "c1", "pause");
	expect(sent).toEqual([["h1", "c1", "pause"]]);
});

// F12: a group pause cancels its members' running tasks. It asks first only when one is working.
test("pausing a group asks first when a member is working, and not when nobody is; resume never asks", async () => {
	const sent = [];
	spyOn(crew, "setGroupStatus").mockImplementation(async (h, id, a) => void sent.push([h, id, a]));
	serverWith(true, "g1");
	const pending = handleGroupAction("h1", "g1", "pause", "Alpha");
	await Promise.resolve();
	expect(ask.current.title).toContain("Alpha");
	ask.current.resolve(false);
	await pending;
	expect(sent).toEqual([]);
	const again = handleGroupAction("h1", "g1", "pause", "Alpha");
	await Promise.resolve();
	ask.current.resolve(true);
	await again;
	expect(sent).toEqual([["h1", "g1", "pause"]]);

	serverWith(false, "g1");
	await handleGroupAction("h1", "g1", "pause", "Alpha");
	await handleGroupAction("h1", "g1", "resume", "Alpha");
	expect(sent.slice(1)).toEqual([
		["h1", "g1", "pause"],
		["h1", "g1", "resume"],
	]);
});

// F8: "Profile" selected the crewmate and showed its chat. The menu now opens the profile, Rename and Customize look
// on the field they name, and Message is the one that shows the chat.
test("profile, rename and look open the profile on their field; message shows the chat", async () => {
	spyOn(crew, "select").mockImplementation(async () => {});
	await handleContextAction("h1", "c1", "profile");
	expect(crewNav.panel).toEqual({ kind: "profile", hostKey: "h1", crewmateId: "c1", focus: undefined });
	await handleContextAction("h1", "c1", "rename");
	expect(crewNav.panel).toMatchObject({ kind: "profile", focus: "name" });
	await handleContextAction("h1", "c1", "look");
	expect(crewNav.panel).toMatchObject({ kind: "profile", focus: "look" });
	expect(crew.select).not.toHaveBeenCalled();
	await handleContextAction("h1", "c1", "message");
	expect(crewNav.panel).toBeNull();
	expect(crew.select).toHaveBeenCalledWith("h1", "c1");
});

// F4: the first mate could never be un-starred.
test("first mate toggles: the pick becomes the hero, choosing it again leaves nobody", async () => {
	localStorage.clear();
	firstMate.reload();
	const mate = (id) => ({ id, name: id, role: "", agent: "omp", approval: "ask", state: "idle", queued: 0 });
	crew.servers = [{ key: "h1", name: "box", ok: true, crewmates: [mate("a"), mate("b")] }];
	expect(firstMate.hero.crewmate.id).toBe("a");
	await handleContextAction("h1", "b", "first_mate");
	expect(firstMate.hero.crewmate.id).toBe("b");
	expect(firstMate.is("h1", "b")).toBe(true);
	await handleContextAction("h1", "b", "first_mate");
	expect(firstMate.hero).toBeNull();
	expect(JSON.parse(localStorage.getItem("crew:favorite"))).toEqual({ "*none*": "" });
});
