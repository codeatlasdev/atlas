// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// "Create a crewmate for this project" in a project row's "…" menu opens the recruit conversation of the Crew with that
// project already picked. The recruit flow is loaded on that click (it stays out of the startup bundle), so the menu
// item must still land there, with the worktree's own folder and branch.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) =>
		cmd === "crew_servers_list" ? [{ host: "atlas-crew@box", name: "box" }] : undefined,
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// Imported after the mocks above, and the kit's menu is the real one (test/uiKit.ts).
await (
	await import("../../../../test/uiKit.ts")
).useRealKit("DropdownMenu", "DropdownMenu/DropdownMenuItem", "Spinner");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Harness } = await import("../../../../test/RowMenuHarness.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { default: WorktreeLine } = await import("../../place/WorktreeLine.svelte");
const { until } = await import("../../../../test/until.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	crewNav.closePanel();
	crew.servers = [];
});

test("Create a crewmate for this project opens the recruit conversation with the worktree's folder and branch", async () => {
	crew.servers = [{ key: "ssh:atlas-crew@box", name: "box", ok: true, crewmates: [] }];
	const target = document.createElement("div");
	document.body.append(target);
	const p = {
		id: "p1",
		name: "shop",
		root: "/Users/me/shop",
		running: false,
		missing: false,
		pinned: false,
	};
	const w = {
		id: "w1",
		name: "coral",
		path: "/Users/me/shop-coral",
		branch: "feat/coral",
	};
	const app = flushSync(() => mount(Harness, { target, props: { p, w } }));
	done = () => (unmount(app), target.remove());

	target.querySelector("[aria-haspopup=menu]").dispatchEvent(new MouseEvent("click", { bubbles: true }));
	flushSync();
	await tick();
	const item = [...document.querySelectorAll("[role=menuitem]")].find((el) =>
		/crewmate/i.test(el.textContent ?? ""),
	);
	expect(item, "the menu offers a crewmate for the project").toBeDefined();
	item.dispatchEvent(new MouseEvent("click", { bubbles: true }));

	await until(() => crewNav.panel?.kind === "recruit", "the recruit conversation opens");
	expect(ws.view).toBe("crew");
	expect(crewNav.panel).toMatchObject({
		kind: "recruit",
		hostKey: "ssh:atlas-crew@box",
		project: {
			name: "shop",
			path: "/Users/me/shop-coral",
			branch: "feat/coral",
		},
	});
});

test("right-click on a worktree line opens the menu of its … button", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const p = {
		id: "w9",
		name: "shop-fix",
		root: "/code/shop-fix",
		parent: "p1",
		running: false,
		pinned: false,
	};
	ws.doc.worktrees = [{ id: "w9", repoId: "p1", path: p.root, name: "fix", lastActivityAt: 1 }];
	const props = { p, open: [], kept: null, onhover: () => {} };
	const app = flushSync(() => mount(WorktreeLine, { target, props }));
	done = () => (unmount(app), target.remove());

	const ev = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
	target.querySelector(".line").dispatchEvent(ev);
	flushSync();
	await tick();
	expect(ev.defaultPrevented).toBe(true);
	const labels = [...document.querySelectorAll("[role=menu][data-state=open] [role=menuitem]")].map((el) =>
		el.textContent.trim(),
	);
	expect(labels).toContain("Rename");
});
