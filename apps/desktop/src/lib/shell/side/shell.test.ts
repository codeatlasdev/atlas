// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// docs/desktop.md "The shell": one sidebar, read through the marks of its shared parts.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => new Promise(() => {}), Channel: class {} }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
await mockModule("@tauri-apps/api/webview", () => ({
	getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit("Spinner", "Button", "Button/IconButton", "Tooltip", "DropdownMenu", "ContextMenu", "Checkbox");

const { flushSync, mount, unmount } = await import("svelte");
const { default: Sidebar } = await import("#lib/components/Sidebar.svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { registeredCommands } = await import("#lib/keymap.svelte.ts");
const { stopNativeSwipe } = await import("#lib/shell/nativeSwipe.ts");
// The sidebar's swipe asked a shell that never answers here: the next file asks its own.
afterAll(stopNativeSwipe);

let done = [];
afterEach(() => (done.forEach((f) => f()), (done = []), (ws.view = "worktree"), (updates.open = false)));
function show() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Sidebar, { target }));
	done.push(() => (unmount(app), target.remove()));
	return target;
}

test("one sidebar: the search, the places, then Settings, and no switch between two worlds", () => {
	const el = show();
	const order = [...el.querySelectorAll("[data-side]")]
		.map((e) => e.dataset.side)
		.filter((side) => side !== "place" && side !== "add");
	expect(order).toEqual(["search", "settings"]);
	// Every place says its name.
	const places = [...el.querySelectorAll("[data-side='place']")];
	expect(places.length).toBeGreaterThanOrEqual(1);
	for (const p of places) expect(p.textContent.trim()).toMatch(/\p{L}{3}/u);
});

test("Settings opens the app's Settings, on the Crew page with a crewmate on screen", () => {
	for (const view of ["worktree", "crew"]) {
		ws.view = view;
		updates.open = false;
		show().querySelector("[data-side='settings']").click();
		expect(updates.open).toBe(true);
		if (view === "crew") expect(updates.section).toBe("crew");
	}
});

// The footer's magnifier is gone: finding projects stays in the + tile's menu (SpaceDots.test.ts), with no project at
// all (noProject.test.ts) and in the command palette.
test("the sidebar keeps Find projects in the command palette", async () => {
	show();
	// The sidebar registers once its effects have run, which is after the mount returns.
	for (let i = 0; i < 100 && !registeredCommands().some((c) => c.id === "atlas::DiscoverProjects"); i++)
		await new Promise((r) => setTimeout(r, 10));
	expect(registeredCommands().map((c) => c.id)).toContain("atlas::DiscoverProjects");
});
