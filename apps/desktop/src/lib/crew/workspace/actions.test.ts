// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { afterAll, afterEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const saved = Object.getOwnPropertyDescriptor(globalThis, "$state");
Object.defineProperty(globalThis, "$state", { value: (v) => v, configurable: true, writable: true });
afterAll(() => {
	// The first mate picked here is remembered on this computer: the next file starts with none.
	localStorage.clear();
	if (saved) Object.defineProperty(globalThis, "$state", saved);
	else delete globalThis.$state;
});

// `crew` is a singleton every later file in the run shares: what a test swaps on it goes back when the test ends (#857).
afterEach(() => mock.restore());

const { ask } = await import("#lib/stores/ask.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { handleContextAction, handleGroupAction, handleMode, togglePauseAll, pauseSummary, pauseSwitch } =
	await import("./actions.svelte.ts");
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

// #685: archiving a crewmate at work asks first (it cancels the running task); an idle one is archived at once with an Undo
// (Restore), and pausing, resuming and restoring are one click and send their action with the crewmate's server and id.
test("archive asks only for a crewmate at work and sends nothing on no; an idle one archives at once with an Undo", async () => {
	const sent = [];
	spyOn(crew, "setStatus").mockImplementation(async (host, id, action) => void sent.push([host, id, action]));
	serverWith(true);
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

	serverWith(false);
	const toasts = [];
	spyOn(toast, "info").mockImplementation((text, opts) => void toasts.push([text, opts]));
	const asked = ask.current;
	await handleContextAction("h1", "c1", "archive");
	expect(ask.current, "an idle crewmate is not asked").toBe(asked);
	expect(sent.at(-1)).toEqual(["h1", "c1", "archive"]);
	expect(toasts[0][0]).toBe("Nami archived");
	expect(toasts[0][1].action.label).toBe("Undo");
	toasts[0][1].action.onClick();
	await Promise.resolve();
	expect(sent.at(-1)).toEqual(["h1", "c1", "restore"]);

	for (const action of ["pause", "resume", "restore"]) await handleContextAction("h2", "c2", action);
	expect(ask.current, "no new question was opened").toBe(asked);
	expect(sent.slice(-3)).toEqual([
		["h2", "c2", "pause"],
		["h2", "c2", "resume"],
		["h2", "c2", "restore"],
	]);
});

test("a refusal of the crew server is said, not thrown", async () => {
	spyOn(crew, "setStatus").mockRejectedValue(new Error("crewmate c1 is archived"));
	await handleContextAction("h1", "c1", "pause");
});

// "Pause all" cancels every running task: it asks first when something runs, includes this computer when it holds a crew,
// tries every server and says in one toast which paused and which did not.
const twoServers = (working) => {
	crew.servers = [
		{ key: "", name: "This computer", ok: true, conn: "ok", crewmates: [] },
		{
			key: "ssh:atlas-crew@a",
			name: "atlas-crew@a",
			ok: true,
			conn: "ok",
			crewmates: [
				{
					id: "c1",
					name: "Nami",
					state: working ? "working" : "idle",
					running_task: working ? { id: "t" } : undefined,
				},
			],
		},
		{ key: "ssh:atlas-crew@b", name: "atlas-crew@b", ok: true, conn: "ok", crewmates: [] },
		{ key: "ssh:atlas-crew@down", name: "atlas-crew@down", ok: false, conn: "unreachable", crewmates: [] },
	];
};

test("pause all asks first when a task is running and pauses nothing on no; an unreachable server and an empty this-computer are left out", async () => {
	twoServers(true);
	const paused = [];
	spyOn(crew, "pauseServer").mockImplementation(async (k) => void paused.push(k));
	const pending = togglePauseAll();
	await Promise.resolve();
	expect(ask.current.destructive).toBe(true);
	expect(ask.current.title ?? ask.current.message ?? JSON.stringify(ask.current)).toContain(
		"1 running task is cancelled",
	);
	ask.current.resolve(false);
	await pending;
	expect(paused).toEqual([]);

	const again = togglePauseAll();
	await Promise.resolve();
	ask.current.resolve(true);
	await again;
	expect(paused).toEqual(["ssh:atlas-crew@a", "ssh:atlas-crew@b"]);
});

test("pause all with nothing running pauses at once, this computer included once it holds a crew, and one failing server does not stop the others", async () => {
	twoServers(false);
	crew.servers[0].crewmates = [{ id: "l1", name: "Local", state: "idle" }];
	const paused = [];
	spyOn(crew, "pauseServer").mockImplementation(async (k) => {
		if (k === "ssh:atlas-crew@b") throw new Error("hostd is restarting");
		paused.push(k);
	});
	const errors = [];
	spyOn(toast, "error").mockImplementation((t) => void errors.push(t));
	const asked = ask.current;
	await togglePauseAll();
	expect(ask.current).toBe(asked);
	expect(paused).toEqual(["", "ssh:atlas-crew@a"]);
	expect(errors).toEqual(["Paused This computer, a, but not b: hostd is restarting"]);
});

// Reported on #1364: Pause all tried every server that answers, so on one this person only joined (a viewer device, or a
// member who is not the owner) it failed with a refusal toast after the others had paused. It acts on the servers they may.
test("pause all leaves out a server this device may not act on, and resume all too", async () => {
	const IROH = "iroh:1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	twoServers(false);
	crew.servers = [
		...crew.servers,
		{ key: IROH, name: "Ship", ok: true, conn: "ok", crewmates: [], device: { scopes: ["read"] } },
	];
	const paused = [];
	spyOn(crew, "pauseServer").mockImplementation(async (k) => void paused.push(k));
	await togglePauseAll();
	expect(paused).toEqual(["ssh:atlas-crew@a", "ssh:atlas-crew@b"]);
	expect(pauseSwitch().targets.map((h) => h.key)).toEqual(["ssh:atlas-crew@a", "ssh:atlas-crew@b"]);

	crew.servers = crew.servers.map((h) => (h.key === IROH ? { ...h, paused: true } : h));
	const resumed = [];
	spyOn(crew, "resumeServer").mockImplementation(async (k) => void resumed.push(k));
	expect(pauseSwitch()).toMatchObject({ resuming: true, targets: [] });
	await togglePauseAll();
	expect(resumed).toEqual([]);
});

test("the summary names the servers that did and did not, in both directions", () => {
	const servers = [{ name: "atlas-crew@a" }, { name: "atlas-crew@b" }];
	const ok = { status: "fulfilled" };
	const bad = { status: "rejected", reason: new Error("nope") };
	expect(pauseSummary(false, servers, [ok, ok])).toEqual({ ok: true, text: "Paused a, b" });
	expect(pauseSummary(true, servers, [ok, ok])).toEqual({ ok: true, text: "Resumed a, b" });
	expect(pauseSummary(false, servers, [bad, bad])).toEqual({ ok: false, text: "Couldn't pause a, b: nope" });
	expect(pauseSummary(true, servers, [ok, bad])).toEqual({ ok: false, text: "Resumed a, but not b: nope" });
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

// #920: Full bypass is never one tap. The question names what it risks, "no" changes nothing, and only "yes" sends the
// switch. The other modes switch at once.
test("switching a crewmate to Full bypass asks first, names the risk, and changes nothing on no", async () => {
	serverWith(false);
	const sent = [];
	spyOn(crew, "setMode").mockImplementation(async (host, id, mode) => void sent.push([host, id, mode]));
	const crewmate = crew.servers[0].crewmates[0];

	const declined = handleMode("h1", crewmate, "full");
	await Promise.resolve();
	expect(ask.current, "the question is open and nothing is sent yet").not.toBeNull();
	expect(ask.current.title).toContain("Nami");
	expect(ask.current.description).toContain(".env");
	expect(ask.current.description).toContain("merge pull requests");
	expect(ask.current.destructive).toBe(true);
	expect(sent).toEqual([]);
	ask.current.resolve(false);
	await declined;
	expect(sent).toEqual([]);

	const accepted = handleMode("h1", crewmate, "full");
	await Promise.resolve();
	ask.current.resolve(true);
	await accepted;
	expect(sent).toEqual([["h1", "c1", "full"]]);

	// Bypass has no such question.
	ask.current = null;
	await handleMode("h1", crewmate, "bypass");
	expect(ask.current).toBeNull();
	expect(sent[1]).toEqual(["h1", "c1", "bypass"]);
});
