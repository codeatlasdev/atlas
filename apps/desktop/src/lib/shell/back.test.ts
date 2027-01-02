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

// Owner's report (alpha.35): from a server's page he opened the Board and there was no way back to where he was.
test("Back goes from a view of the crew to the server's page it was opened from, then to the workbench", async () => {
	const { crew } = await import("#lib/stores/crew.svelte.ts");
	const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
	const { crewView } = await import("#lib/crew/crewView.svelte.ts");
	const { showView } = await import("#lib/crew/crewViews.ts");
	const { here } = await import("./here.svelte.ts");
	const servers = crew.servers;
	crew.servers = [{ key: "ssh:a@north", name: "a@north", crewmates: [], ok: true }];
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {}, recentTabs: {} });
	ws.doc.worktrees = [{ id: "shop", repoId: "shop", path: "/shop", name: "shop", isMain: true }];
	shell.history = { entries: [], at: -1 };
	// What the page does after every change of place.
	const note = () =>
		shell.note(
			here.page
				? { worktreeId: "", tabId: null, page: here.page }
				: { worktreeId: "shop", tabId: ws.focusedTab("shop")?.id ?? null },
		);
	try {
		ws.select("shop");
		ws.view = "worktree";
		note();
		crewNav.openSettings({ hostKey: "ssh:a@north" });
		note();
		showView("board");
		note();
		shell.go(-1);
		note();
		expect(crewNav.panel).toMatchObject({ kind: "settings", hostKey: "ssh:a@north" });
		expect(here.place).toEqual({ kind: "server", key: "ssh:a@north" });
		shell.go(-1);
		note();
		expect(ws.view).toBe("worktree");
		shell.go(1);
		shell.go(1);
		expect([ws.view, crewView.value, crewNav.panel]).toEqual(["crew", "board", null]);
	} finally {
		crew.servers = servers;
		ws.view = "worktree";
		crewNav.dropPanel();
		crewNav.scope = null;
		crewView.value = "chat";
	}
});
