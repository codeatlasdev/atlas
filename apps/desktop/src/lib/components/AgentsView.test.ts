// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: an activity row of a closed tab did nothing when clicked. It opens the worktree the agent worked in.
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Select", "EmptyState", "Card");
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: AgentsView } = await import("./AgentsView.svelte");

const saved = [
	ws.doc.worktrees,
	ws.doc.tabs,
	ws.doc.feed,
	store.projects,
	store.selected,
	ws.select,
	ws.view,
];
ws.doc.worktrees = [{ id: "w", repoId: "w", path: "/w", name: "w", isMain: true, branch: "main" }];
ws.doc.tabs = [];
ws.doc.feed = [{ ts: 1, worktreeId: "w", tabId: "gone", agent: "omp", state: "done" }];
store.projects = [{ id: "w", name: "shop" }];
const selected = [];
ws.select = (id) => void selected.push(id);
const target = document.createElement("div");
document.body.append(target);
let app;
afterAll(() => {
	unmount(app);
	target.remove();
	[ws.doc.worktrees, ws.doc.tabs, ws.doc.feed, store.projects, store.selected, ws.select, ws.view] = saved;
});

test("clicking the activity of a closed tab opens the worktree it happened in", () => {
	app = flushSync(() => mount(AgentsView, { target, props: { mode: "agents" } }));
	ws.view = "agents";
	target.querySelector("button.line").dispatchEvent(new MouseEvent("click", { bubbles: true }));
	flushSync();
	expect(selected).toEqual(["w"]);
	expect(ws.view).toBe("worktree");
});

// The header counted "1 total" above "No agent activity yet": only working agents were listed.
test("every open agent is listed, whatever its state, and opens from there", () => {
	ws.doc.tabs = [{ id: "idle1", worktreeId: "w", kind: "terminal", agent: "omp", pty: "p" }];
	ws.doc.feed = [];
	const host = document.createElement("div");
	document.body.append(host);
	const view = flushSync(() => mount(AgentsView, { target: host, props: { mode: "agents" } }));
	expect([...host.querySelectorAll("button.line")].map((b) => b.querySelector("b").textContent)).toEqual([
		"omp",
	]);
	unmount(view);
	host.remove();
});
