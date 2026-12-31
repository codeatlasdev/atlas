// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { shell } = await import("./shell.svelte.ts");

const doc = { ...ws.doc };
afterAll(() => Object.assign(ws.doc, doc));

// Review of 2026-12-31: Back to a tab that works in another worktree now was taken for a new visit, every time.
test("Back goes past a tab that moved to another worktree", () => {
	const copy = (id) => ({ id, repoId: "shop", path: `/${id}`, name: id, isMain: id === "shop" });
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {}, recentTabs: {} });
	ws.doc.worktrees = [copy("shop"), copy("fix")];
	// What the page does after every change of place.
	const here = () => shell.note({ worktreeId: ws.selected.id, tabId: ws.focusedTab(ws.selected.id).id });
	const open = (at, path) => {
		const t = ws.openTab(at, { kind: "editor", label: path, path });
		here();
		return t.id;
	};
	ws.select("shop");
	const first = open("shop", "first.ts");
	const moved = open("shop", "moved.ts");
	open("shop", "last.ts");
	ws.tab(moved).worktreeId = "fix";
	const back = () => (shell.go(-1), here(), ws.focusedTab("shop").id);
	expect([back(), back()]).toEqual([moved, first]);
	expect(shell.canGo(1)).toBe(true);
});
