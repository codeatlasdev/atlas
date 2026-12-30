// @ts-nocheck bun test runtime types are not part of the app tsconfig
// 1.5.0-alpha.33, reported by the maintainer: with a crewmate's conversation on screen, ⌘W closed a terminal of the
// Projects side, which was not even visible. A command acts on what is on screen, or on nothing. Real command
// registry, keymap, workspace, crew stores and the kit's layer stack; only the native side is a fake.
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const calls: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => (calls.push(cmd), null),
	Channel: class {},
}));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));

const kit = await import("../../../test/uiKit.ts");
await kit.installUiKit();
const { openLayer } = await kit.realKitModule("primitives/layer.js");
const { register, runCommand, dispatchStroke, registeredCommands, allCommands } =
	await import("#lib/keymap.svelte.ts");
const { defaultKeymap, normalize } = await import("#lib/keys.ts");
const { startModalWatch } = await import("#lib/modalOpen.ts");
const { shellCommands } = await import("./commands.svelte.ts");
const { themeCommands } = await import("./themeCommands.svelte.ts");
const { onKeydown } = await import("./windowKeys.ts");
const { host } = await import("#lib/host.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
// Loaded ahead, so a press is over within a tick (the app loads them on the first one).
await import("./closeActive.ts");
await import("#lib/crew/closeInCrew.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");
const { taskTerminal } = await import("#lib/crew/terminal/taskTerminal.svelte.ts");

const saved = { doc: { ...ws.doc }, view: ws.view, projects: store.projects, selected: store.selected };
const real = {};
let unregister;
let stopModals;
beforeAll(() => {
	unregister = register(shellCommands());
	stopModals = startModalWatch();
	for (const k of ["ptyRunning", "ptyKill", "ptyClose"]) real[k] = host[k];
	Object.assign(host, {
		ptyRunning: async () => ({
			loses: false,
			known: true,
			name: null,
			busy: false,
			helpers: 0,
			commands: [],
		}),
		ptyKill: async () => {},
		ptyClose: async () => {},
	});
});
afterAll(() => {
	unregister();
	stopModals();
	crew.dispose();
	Object.assign(host, real);
	Object.assign(ws.doc, saved.doc);
	ws.view = saved.view;
	store.projects = saved.projects;
	store.selected = saved.selected;
});

/** A project with a live terminal and a second tab, the Projects view in front. */
let terminal;
beforeEach(() => {
	calls.length = 0;
	store.projects = [
		{ id: "p1", name: "shop", kind: "project", running: true, root: "/tmp/shop", parent: null },
	];
	store.selected = "p1";
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {}, bottomGroup: {}, closed: {} });
	ws.doc.worktrees = [{ id: "p1", repoId: "p1", name: "shop", path: "/tmp/shop" }];
	ws.doc.selected = "p1";
	ws.view = "worktree";
	ws.openTab("p1", { kind: "editor", label: "a.txt", path: "a.txt" });
	terminal = ws.openTab("p1", { kind: "terminal", label: "omp", pty: "pty1" });
});
afterEach(() => {
	crewNav.closePanel();
	taskTerminal.open = null;
	crew.selected = null;
	crewView.value = "chat";
	ws.view = "worktree";
});

const conversation = () => {
	ws.view = "crew";
	crewView.value = "chat";
	crew.selected = { hostKey: "", crewmateId: "ada", hostName: "Mac" };
};
/** Long enough for a tab to have closed: a close loads its rules and its guard, then asks the host. Zero would call every close "nothing". */
const settle = async () => {
	await Promise.all([
		import("./closeActive.ts"),
		import("./closeGuard.ts"),
		import("#lib/crew/closeInCrew.ts"),
	]);
	for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};
/** What the native menu's Close item and ⌘W do. */
const close = async () => {
	runCommand("pane::CloseActiveItem");
	await settle();
};
const open = () => ws.tabsOf("p1").map((t) => t.id);

test("⌘W on a crewmate's conversation closes the conversation, never the terminal behind it", async () => {
	conversation();
	const before = open();
	await close();
	expect(open()).toEqual(before);
	expect(crew.selected).toBeNull();
	// Back on the project's page, which has nothing to close: nothing happens, and nothing reaches the workbench.
	expect(ws.view).toBe("project");
	await close();
	expect(open()).toEqual(before);
	expect(ws.view).toBe("project");
});

test("in the Crew, ⌘W goes from the innermost out: dialog, panel, terminal view, conversation", async () => {
	conversation();
	taskTerminal.open = { hostKey: "", crewmateId: "ada", pty: { pty: "crew1" } };
	crewNav.openProfile("", "ada");
	const dialog = document.createElement("dialog");
	document.body.append(dialog);
	const layer = openLayer(dialog, { kind: "modal", onDismiss: () => (layer.close(), dialog.remove()) });
	const state = () => [dialog.isConnected, !!crewNav.panel, !!taskTerminal.open, !!crew.selected];

	await close();
	expect(state()).toEqual([false, true, true, true]);
	await close();
	expect(state()).toEqual([false, false, true, true]);
	await close();
	expect(state()).toEqual([false, false, false, true]);
	await close();
	expect(state()).toEqual([false, false, false, false]);
	expect(open()).toContain(terminal.id);
});

test("a sheet the app draws itself closes on ⌘W, and the tab behind it stays", async () => {
	const sheet = document.createElement("div");
	sheet.setAttribute("aria-modal", "true");
	sheet.addEventListener("keydown", (e) => e.key === "Escape" && sheet.remove());
	document.body.append(sheet);
	await close();
	expect(sheet.isConnected).toBe(false);
	expect(open()).toContain(terminal.id);
});

test("with Settings open, ⌘W closes Settings and no other shortcut reaches the page", async () => {
	const dialog = document.createElement("dialog");
	document.body.append(dialog);
	const layer = openLayer(dialog, { kind: "modal", onDismiss: () => (layer.close(), dialog.remove()) });
	const before = open();
	expect(dispatchStroke("cmd-t")).toBe(false);
	expect(dispatchStroke("cmd-w")).toBe(true);
	await settle();
	expect(dialog.isConnected).toBe(false);
	expect(open()).toEqual(before);
});

test("in Projects, ⌘W closes the focused tab as before", async () => {
	runCommand("pane::CloseActiveItem");
	await until(() => !open().includes(terminal.id), "the focused tab to close");
});

for (const where of ["crew", "agents", "project", "waiting"]) {
	test(`${where}: no shortcut touches the project's tabs, panes or terminals`, async () => {
		ws.view = where;
		ws.doc.closed.p1 = [{ kind: "terminal", label: "old", index: 0 }];
		const before = JSON.stringify([ws.doc.tabs, ws.doc.groups, ws.doc.layouts, ws.doc.closed]);
		// Every default key but the ones whose job is to change what is on screen.
		const moves = /^(atlas::(ToggleCrew|RecentWorktree|NewAgentSession|NextWaitingChat)|agent::|shell::)/;
		for (const [key, id] of Object.entries(defaultKeymap(true)))
			if (!moves.test(id)) dispatchStroke(normalize(key));
		await settle();
		expect(JSON.stringify([ws.doc.tabs, ws.doc.groups, ws.doc.layouts, ws.doc.closed])).toBe(before);
		const offered = allCommands().map((c) => c.id);
		for (const id of ["workspace::NewTerminal", "pane::SplitRight", "atlas::StopStack", "git::Diff"])
			expect(offered).not.toContain(id);
	});
}

test("an atlas.yaml bare key runs the project's action only with the project on screen", () => {
	const configs = store.configs;
	const live = store.live;
	store.configs = { p1: { services: [], actions: [{ key: "r", label: "Reset", run: "x" }] } };
	const press = () => {
		const e = new KeyboardEvent("keydown", { key: "r", cancelable: true });
		onKeydown(e);
		return e.defaultPrevented;
	};
	try {
		ws.view = "crew";
		expect(press()).toBe(false);
		ws.view = "agents";
		expect(press()).toBe(false);
	} finally {
		store.configs = configs;
		store.live = live;
	}
});

// A command added without saying where it applies would be delivered to hidden things. The type makes it required;
// this holds for what the type checker does not see.
test("every command says where it applies", () => {
	const all = [...registeredCommands(), ...themeCommands()];
	const silent = all.filter((c) => c.on !== "anywhere" && !c.on?.length).map((c) => c.id);
	expect(silent).toEqual([]);
});
