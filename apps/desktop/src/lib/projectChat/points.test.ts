// @ts-nocheck bun test runtime types are not part of the app tsconfig
// What `@` lists first stands there from the start: a row that came in above the others would put one of them under the
// pointer in place of the one that was there.
import "../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

let status;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => (cmd === "git_status" ? status() : cmd === "host_call" ? { sessions: [] } : null),
	Channel: class {},
}));
const { Points } = await import("./points.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const saved = { doc: { ...ws.doc }, projects: store.projects };
afterAll(() => {
	Object.assign(ws.doc, saved.doc);
	store.projects = saved.projects;
});
beforeEach(() => {
	store.projects = [{ id: "shop", name: "shop", kind: "project", root: "/w/shop", parent: null }];
	ws.doc.worktrees = [
		{ id: "shop", repoId: "shop", name: "shop", path: "/w/shop", branch: "main", isMain: true },
	];
});
const marks = (points) => points.list([], "omp").map((p) => [p.mark, p.detail, p.off]);

test("what is not committed has its row before git answers, and keeps it with what it said", async () => {
	status = () => ({ branch: "main", entries: [{ path: "src/cart.ts", x: " ", y: "M" }] });
	const points = new Points("shop", "c1");
	expect(marks(points)).toEqual([["@changes", undefined, undefined]]);
	await points.read();
	expect(marks(points)).toEqual([["@changes", "What is not committed: 1 file", undefined]]);
});

test("with everything committed the row stays, says so and can still be taken", async () => {
	status = () => ({ branch: "main", entries: [{ path: "dist", x: "!", y: "!" }] });
	const points = new Points("shop", "c1");
	await points.read();
	expect(marks(points)).toEqual([["@changes", "Everything is committed", undefined]]);
});

test("a folder without git has no such row", async () => {
	status = () => Promise.reject("not a git repository");
	const points = new Points("shop", "c1");
	await points.read();
	expect(marks(points)).toEqual([]);
});
