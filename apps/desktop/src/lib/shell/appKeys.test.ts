// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Review of the joined app: the Board has its key from every view (fault 12); what acts on a crewmate is offered only
// with that crewmate on screen, under its name; every door that starts something starts where `Run on` says (fault 8).
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import fixture from "#lib/__fixtures__/computers-scene.json";

let unreadable = false;
let kept: unknown;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		if (cmd === "computers_list") {
			if (unreadable) throw new Error("the list did not come");
			return fixture;
		}
		if (cmd === "settings_get") return { runOn: kept };
		if (cmd === "host_call") return { engines: {}, sessions: [] };
		return null;
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
const kit = await import("../../../test/uiKit.ts");
await kit.installUiKit();
const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount } = await import("svelte");
const { register, allCommands, runCommand, dispatchStroke } = await import("#lib/keymap.svelte.ts");
const { shellCommands } = await import("./commands.svelte.ts");
const { crewCommands } = await import("#lib/place/commands.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { worktrees } = await import("#lib/stores/worktrees.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");
const { computers } = await import("#lib/computers/computers.svelte.ts");
const { createItems } = await import("./goItems.svelte.ts");
const { default: NewChat } = await import("#lib/projectChat/NewChat.svelte");

const saved = { doc: { ...ws.doc }, view: ws.view, projects: store.projects, selected: store.selected };
const real = {
	launch: agents.launch,
	newTerminal: ws.newTerminal,
	create: worktrees.create,
	list: agents.list,
};
const started: string[] = [];
const said: string[] = [];
let off;
beforeAll(() => {
	off = [register(shellCommands()), register(crewCommands())];
	agents.launch = async (id) => void started.push(id);
	ws.newTerminal = async (id) => void started.push(id);
	worktrees.create = async (req) => void started.push(req.repoId);
	toast.error = (text) => said.push(text);
});
afterAll(() => {
	off.forEach((f) => f());
	Object.assign(agents, { launch: real.launch, list: real.list });
	ws.newTerminal = real.newTerminal;
	worktrees.create = real.create;
	Object.assign(ws.doc, saved.doc);
	ws.view = saved.view;
	store.projects = saved.projects;
	store.selected = saved.selected;
	crew.dispose();
	crew.servers = [];
});

const copy = (id, computer, root) => ({
	id,
	name: "shop",
	kind: "project",
	root,
	computer,
	key: "github.com/acme/shop",
	parent: null,
	// Its own icon: no search for a logo goes on into the next file.
	identity: { icon: { kind: "emoji", value: "🛒" } },
});
beforeEach(() => {
	unreadable = false;
	kept = undefined;
	started.length = said.length = 0;
	computers.list = [];
	computers.ready = false;
	computers.remembered = undefined;
	agents.list = [{ id: "claude", label: "Claude Code", installed: true, chat: true }];
	store.projects = [
		copy("shop", "n-mac", "/w/shop"),
		copy("shop-box", "n-build", "/srv/shop"),
		copy("shop-win", "n-win", "/w/win"),
	];
	store.selected = "shop";
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {} });
	ws.doc.worktrees = store.projects.map((p) => ({
		id: p.id,
		repoId: p.id,
		name: p.name,
		path: p.root,
		isMain: true,
	}));
	ws.doc.selected = "shop";
	ws.view = "worktree";
});
afterEach(() => {
	crewNav.dropPanel();
	crew.selected = null;
	crew.servers = [];
	crewView.value = "chat";
});

const chose = (computer) => (kept = { computer: { shop: computer }, same: {} });
const offered = () => allCommands().map((c) => c.id);
const named = (id) => allCommands().find((c) => c.id === id)?.label;
const team = (extra = {}) => {
	crew.servers = [
		{
			key: "",
			name: "Here",
			ok: true,
			conn: "ok",
			paused: false,
			crewmates: [
				{ id: "n", name: "Nami", role: "", agent: "omp", approval: "ask", state: "idle", queued: 0 },
			],
			...extra,
		},
	];
};

test("the Board has its key from the workbench, Agents, Waiting and Computers", () => {
	team();
	for (const view of ["worktree", "agents", "waiting", "computers"]) {
		ws.view = view;
		crewView.value = "chat";
		expect(dispatchStroke("shift-cmd-c")).toBe(true);
		expect([ws.view, crewView.value]).toEqual(["crew", "board"]);
	}
});

test("View profile and Rename are offered with the crewmate on screen, under its name, and nowhere else", () => {
	team();
	crew.selected = { hostKey: "", crewmateId: "n", hostName: "Here" };
	ws.view = "crew";
	expect(
		[named("atlas::CrewmateProfile"), named("atlas::RenameCrewmate")].every((l) => l?.includes("Nami")),
	).toBe(true);
	for (const view of ["board", "organization"]) {
		crewView.value = view;
		expect(offered()).not.toContain("atlas::CrewmateProfile");
		expect(offered()).not.toContain("atlas::RenameCrewmate");
	}
	crewView.value = "chat";
	crewNav.openSettings({ hostKey: "" });
	crewNav.panel = { kind: "settings", hostKey: "h", section: "people" };
	expect(offered()).not.toContain("atlas::RenameCrewmate");
});

test("New group is offered only with a server that can keep it", () => {
	team();
	expect(offered()).not.toContain("atlas::NewCrewGroup");
	team({ key: "ssh:box" });
	expect(offered()).toContain("atlas::NewCrewGroup");
});

const settle = () => new Promise((r) => setTimeout(r, 20));
const doors = {
	"the chat shortcut": () => runCommand("atlas::NewAgentChat"),
	"a new agent session": () => runCommand("atlas::NewAgentSession"),
	"a new terminal": () => runCommand("workspace::NewTerminal"),
	"a new worktree from ⌘K": () => createItems("fix")[0].run(),
	"the box of an empty worktree": () => {
		const target = document.createElement("div");
		document.body.append(target);
		const view = mount(NewChat, { target, props: { worktreeId: "shop", agent: "claude" } });
		flushSync();
		const box = target.querySelector("textarea");
		box.value = "fix the cart";
		box.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
		box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
		return () => (unmount(view), target.remove(), localStorage.clear());
	},
};

for (const [door, open] of Object.entries(doors)) {
	test(`${door}: starts on the chosen computer`, async () => {
		chose("n-build");
		const done = open();
		await until(() => started.length, "something started");
		expect(started).toEqual(["shop-box"]);
		done instanceof Function && done();
	});

	test(`${door}: with the chosen computer unreadable, says so and starts nothing here`, async () => {
		chose("n-build");
		unreadable = true;
		const done = open();
		await until(() => said.length || started.length, "a word or a start");
		await settle();
		expect([started, said.length]).toEqual([[], 1]);
		done instanceof Function && done();
	});
}

test("with nothing chosen, an unreadable list never stops work here", async () => {
	unreadable = true;
	runCommand("workspace::NewTerminal");
	await until(() => started.length, "the terminal");
	expect(started).toEqual(["shop"]);
});

test("a chosen computer that is away starts nothing and says why", async () => {
	chose("n-win");
	runCommand("atlas::NewAgentSession");
	await until(() => said.length || started.length, "a word or a start");
	await settle();
	expect(started).toEqual([]);
	expect(said[0]).toContain(fixture.find((c) => c.id === "n-win").name);
});
