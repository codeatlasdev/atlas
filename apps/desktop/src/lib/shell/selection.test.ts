// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: Atlas reopened on the first project instead of the worktree that was open, and switching to it during the
// first render crashed the tab strip ("items.get(key).e"), leaving both space layers showing the same project.
import "../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { followSelection, layerWorktree } = await import("./selection.ts");

const saved = [
	ws.doc,
	ws.loaded,
	store.projects,
	store.loaded,
	store.selected,
	ws.select,
	ws.ensureLayout,
	ws.ensurePanel,
];
const selected = [];
ws.select = (id) => (selected.push(id), (ws.doc.selected = id));
ws.ensureLayout = ws.ensurePanel = () => {};
afterAll(() => {
	[
		ws.doc,
		ws.loaded,
		store.projects,
		store.loaded,
		store.selected,
		ws.select,
		ws.ensureLayout,
		ws.ensurePanel,
	] = saved;
});
const wt = (id, repoId = id) => ({ id, repoId, path: `/${id}`, name: id, isMain: id === repoId });
beforeEach(() => {
	selected.length = 0;
	ws.doc = { ...saved[0], worktrees: [wt("q1"), wt("q2"), wt("fix", "q2")], selected: "q2" };
	ws.loaded = store.loaded = true;
	store.projects = [
		{ id: "q1", name: "q1" },
		{ id: "q2", name: "q2" },
		{ id: "fix", name: "fix", parent: "q2" },
	];
	store.selected = null;
});

test("opening the app comes back to the worktree that was open", () => {
	for (const id of ["q2", "fix"]) {
		ws.doc.selected = id;
		store.selected = null;
		followSelection();
		expect([store.selected, ws.doc.selected]).toEqual([id, id]);
	}
	expect(selected).toEqual([]);
});

test("with nothing saved, or a saved worktree that is gone, the first project opens", () => {
	for (const gone of [null, "deleted"]) {
		ws.doc.selected = gone;
		store.selected = null;
		followSelection();
		expect([store.selected, ws.doc.selected]).toEqual(["q1", "q1"]);
	}
});

test("a choice already made wins over the saved one", () => {
	store.selected = "q1";
	followSelection();
	expect(ws.doc.selected).toBe("q1");
});

test("a space's layer never renders another space's worktree", () => {
	// The instant between the two selections changing: the current layer is q1, the workspace still says q2's.
	expect(layerWorktree(true, wt("q2"), "q1", "q1", "q1")).toBe("q1");
	expect(layerWorktree(true, wt("fix", "q2"), "q2", "q2", "q2")).toBe("fix");
	expect(layerWorktree(false, wt("fix", "q2"), "q2", "q1", "q2")).toBe("q2");
});
