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

const saved = [ws.doc.worktrees, ws.doc.tabs, store.projects, store.loaded, store.selected, ws.view];
afterAll(() => {
	stopNativeSwipe();
	[ws.doc.worktrees, ws.doc.tabs, store.projects, store.loaded, store.selected, ws.view] = saved;
	delete agents.status.typed;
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
	path: `/trees/${id}`,
	name: id,
	isMain: id === "atlas",
	branch: id === "atlas" ? "main" : `feat/${id}`,
});
let el;
let app;
beforeEach(() => {
	ws.view = "worktree";
	const ids = Array.from({ length: 60 }, (_, i) => `wt-${i + 1}`);
	store.projects = [project("atlas"), ...ids.map((id) => project(id, { parent: "atlas", branch: id }))];
	store.loaded = true;
	store.selected = "atlas";
	ws.doc.worktrees = ["atlas", ...ids].map(worktree);
	ws.doc.tabs = [];
	el = document.createElement("div");
	document.body.append(el);
	app = flushSync(() => mount(Sidebar, { target: el }));
});
afterEach(() => {
	unmount(app);
	el.remove();
	sidebar.filter = "";
	delete agents.status.typed;
});
const open = (...tabs) =>
	flushSync(() => {
		ws.doc.tabs = tabs.map((t) => ({ kind: "terminal", label: "Terminal", createdAt: 1, ...t }));
	});
const agent = () => {
	open(
		{ id: "typed", worktreeId: "wt-41", pty: "p", agent: "omp" },
		{ id: "sh", worktreeId: "wt-7", pty: "q" },
	);
	flushSync(() =>
		agents.apply("typed", { agent: "omp", state: "working", state_started_at: 5, title: "Fix the button" }),
	);
};
const rows = () => [...el.querySelectorAll("nav .work .go")];
const names = () => rows().map((r) => r.querySelector(".name").textContent);

test("a project lists its conversations and terminals, whichever copy they run in, and no worktree", () => {
	expect(rows()).toHaveLength(0);
	// Nothing open, nothing listed: New chat leads the sidebar and the box is on screen.
	expect(el.querySelector("nav").textContent).not.toContain("Terminals and chats");
	agent();
	expect(names()).toEqual(["Fix the button", "Terminal"]);
	expect(el.querySelector("nav").textContent).not.toContain("wt-59");
});

test("a press on a row in a worktree brings its tab to the front", () => {
	agent();
	const went = [];
	const activate = ws.activate;
	ws.view = "agents";
	ws.activate = (id) => void went.push(id);
	try {
		rows()[1].click();
		flushSync();
	} finally {
		ws.activate = activate;
	}
	expect(went.at(-1)).toBe("sh");
	expect([ws.view, store.selected]).toEqual(["worktree", "wt-7"]);
});

test("the filter finds a row by its name, its branch and its folder", () => {
	agent();
	for (const [text, found] of [
		["the button", ["Fix the button"]],
		["feat/wt-7", ["Terminal"]],
		["/trees/wt-41", ["Fix the button"]],
	]) {
		flushSync(() => (sidebar.filter = text));
		expect(names()).toEqual(found);
	}
});

test("two rows of one name say their branch", () => {
	open({ id: "a", worktreeId: "wt-1", pty: "p" }, { id: "b", worktreeId: "wt-2", pty: "q" });
	expect(rows().map((r) => r.querySelector(".at").textContent)).toEqual(["wt-1", "wt-2"]);
});
