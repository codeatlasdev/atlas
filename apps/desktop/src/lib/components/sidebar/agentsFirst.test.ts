// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Incident (2026-12-29): one project, some sixty worktrees, and an agent the owner had typed in one of them. The sidebar
// listed the sixty in the order they were made and no agent at all: he closed the app because he could not find it.
import "../../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => new Promise(() => {}), Channel: class {} }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
await mockModule("@tauri-apps/api/webview", () => ({
	getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit("Spinner", "Button", "Button/IconButton", "Tooltip", "DropdownMenu", "ContextMenu", "Checkbox");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Sidebar } = await import("../Sidebar.svelte");
const { sidebar } = await import("./state.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { stopNativeSwipe } = await import("#lib/shell/nativeSwipe.ts");

const saved = [
	ws.doc.worktrees,
	ws.doc.tabs,
	store.projects,
	store.loaded,
	store.selected,
	ws.view,
	ws.appMode,
];
afterAll(() => {
	stopNativeSwipe();
	[ws.doc.worktrees, ws.doc.tabs, store.projects, store.loaded, store.selected, ws.view, ws.appMode] = saved;
	delete agents.status.typed;
	sidebar.openRest = {};
});

const project = (id, more = {}) => ({
	id,
	name: id,
	root: `/${id}`,
	branch: "main",
	running: false,
	...more,
});
const worktree = (id) => ({
	id,
	repoId: "atlas",
	path: `/${id}`,
	name: id,
	isMain: id === "atlas",
	branch: id,
});
let el;
let app;
beforeEach(() => {
	ws.appMode = "ide";
	ws.view = "worktree";
	const ids = Array.from({ length: 60 }, (_, i) => `wt-${i + 1}`);
	store.projects = [project("atlas"), ...ids.map((id) => project(id, { parent: "atlas", branch: id }))];
	store.loaded = true;
	store.selected = "atlas";
	ws.doc.worktrees = ["atlas", ...ids].map(worktree);
	ws.doc.tabs = [
		{ id: "typed", worktreeId: "wt-41", kind: "terminal", label: "Terminal", pty: "p", createdAt: 1 },
	];
	el = document.createElement("div");
	document.body.append(el);
	app = flushSync(() => mount(Sidebar, { target: el }));
});
afterEach(() => {
	unmount(app);
	el.remove();
	sidebar.filter = "";
	sidebar.openRest = {};
});
const typed = (more = {}) =>
	flushSync(() =>
		agents.apply("typed", {
			agent: "omp",
			state: "working",
			state_started_at: 5,
			title: "Fix the button",
			...more,
		}),
	);
const rows = () =>
	[...el.querySelectorAll("nav .nested")].map((r) => r.textContent.replace(/\s+/g, " ").trim());
const find = (text) => [...el.querySelectorAll("nav button")].find((b) => b.textContent.includes(text));

test("an agent typed in any worktree is the project's first line, and one click opens its terminal", () => {
	expect(rows().some((r) => r.includes("Fix the button"))).toBe(false);
	typed();
	expect(rows()[0]).toContain("Fix the button");
	const went = [];
	const activate = ws.activate;
	ws.view = "agents";
	ws.activate = (id) => void went.push(id);
	try {
		find("Fix the button").click();
		flushSync();
	} finally {
		ws.activate = activate;
	}
	// Selecting the worktree opens its last tab first; the agent's is the one that stays.
	expect(went.at(-1)).toBe("typed");
	expect([ws.view, store.selected]).toEqual(["worktree", "wt-41"]);
	typed({ state: "idle", ended: true });
	expect(rows().some((r) => r.includes("Fix the button"))).toBe(false);
});

test("the worktrees nobody uses are one line with their number, which opens them", () => {
	typed();
	// The agent, the main checkout and the line for the others: the agent's own worktree is not said twice.
	expect(rows()).toHaveLength(3);
	const more = find("60 more worktrees");
	expect(more.getAttribute("aria-expanded")).toBe("false");
	flushSync(() => more.click());
	expect(rows()).toHaveLength(63);
	flushSync(() => more.click());
	// A terminal without an agent is in use too, and only its worktree can say so.
	typed({ state: "idle", ended: true });
	expect(rows()).toHaveLength(3);
	expect(rows()[1]).toContain("wt-41");
});

test("a filter looks in all of them, and finds an agent by its name", () => {
	typed();
	flushSync(() => (sidebar.filter = "wt-59"));
	expect(rows().some((r) => r.includes("wt-59"))).toBe(true);
	flushSync(() => (sidebar.filter = "the button"));
	expect(rows()[0]).toContain("Fix the button");
});
