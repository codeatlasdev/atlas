// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: an activity row of a closed tab did nothing when clicked. It opens the worktree the agent worked in.
import "../../../test/setup.ts";
import { afterAll, expect, jest, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Select", "EmptyState", "Card");
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { clock } = await import("#lib/clock.svelte.ts");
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
	if (app) unmount(app);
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

test("a session whose tab and worktree are both gone has nowhere to go, and its line says so", () => {
	const kept = ws.doc.feed;
	ws.doc.feed = [{ ts: 1, worktreeId: "removed", tabId: "gone", agent: "omp", state: "done", text: "Bye" }];
	const host = document.createElement("div");
	document.body.append(host);
	const view = flushSync(() => mount(AgentsView, { target: host, props: { mode: "agents" } }));
	expect(host.querySelector("button.line").disabled).toBe(true);
	unmount(view);
	host.remove();
	ws.doc.feed = kept;
});

// The header counted "1 total" above "No agent activity yet": only working agents were listed.
test("every open agent is listed, whatever its state, and opens from there", () => {
	ws.doc.tabs = [
		{ id: "idle1", worktreeId: "w", kind: "terminal", label: "omp", agent: "omp", pty: "p", createdAt: 1 },
	];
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

const show = (mode) => {
	const host = document.createElement("div");
	document.body.append(host);
	const view = flushSync(() => mount(AgentsView, { target: host, props: { mode } }));
	return { host, done: () => (unmount(view), host.remove()) };
};

// UX audit row 12: the feed was keyed by index, and new entries are prepended: every event rebuilt every row, which
// dropped the hover, the focus and the selected text.
test("a new event adds a row and leaves the others alone", () => {
	ws.doc.tabs = [];
	ws.doc.feed = [{ ts: 1, worktreeId: "w", tabId: "a", agent: "omp", state: "done" }];
	const { host, done } = show("agents");
	const row = host.querySelector("button.line");
	row.focus();
	ws.pushFeed({ ts: 2, worktreeId: "w", tabId: "b", agent: "omp", state: "working" });
	flushSync();
	const rows = [...host.querySelectorAll("button.line")];
	expect(rows).toHaveLength(2);
	expect(rows[1]).toBe(row);
	expect(document.activeElement).toBe(row);
	done();
});

// UX flows audit row 18: "in this state for 5s" was read once and never moved.
test("the age of an agent's state moves with the clock", () => {
	// The shared clock ticks on the timers of whoever subscribed first, maybe another file: `refresh` is its tick here.
	jest.useFakeTimers();
	jest.setSystemTime(100_000);
	clock.refresh();
	ws.doc.feed = [];
	ws.doc.tabs = [
		{ id: "idle1", worktreeId: "w", kind: "terminal", agent: "omp", pty: "p", createdAt: 95_000 },
	];
	const { host, done } = show("dashboard");
	expect(host.textContent).toContain("5s");
	jest.setSystemTime(220_000);
	clock.refresh();
	flushSync();
	expect(host.textContent).toContain("2m");
	done();
	jest.useRealTimers();
	clock.refresh();
});
