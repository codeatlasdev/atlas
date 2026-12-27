// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// docs/desktop.md "The shell": someone who learned one sidebar finds search, places, status and settings in the other.
// Both real sidebars are mounted and read through the marks of the shared parts, so a sidebar that grows its own
// version of one of them fails here.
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
const { default: CrewSidebar } = await import("#lib/crew/workspace/CrewSidebar.svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");

let done = [];
afterEach(() => (done.forEach((f) => f()), (done = []), (ws.appMode = "ide"), (updates.open = false)));
function show(Component, props = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Component, { target, props }));
	done.push(() => (unmount(app), target.remove()));
	return target;
}
const sidebars = () => [
	["ide", () => show(Sidebar)],
	["crew", () => show(CrewSidebar, { onintegrations() {}, onsettings() {}, onhelp() {} })],
];
const order = (el) =>
	[...el.querySelectorAll("[data-side]")].map((e) => e.dataset.side).filter((s) => s !== "place");

test("both sidebars read in one order: the switch, the search, the places, then Settings", () => {
	for (const [mode, render] of sidebars()) {
		ws.appMode = mode;
		const el = render();
		expect(order(el).filter((s) => s !== "add")).toEqual(["switch", "search", "settings"]);
		const places = [...el.querySelectorAll("[data-side='place']")];
		expect(places.length).toBeGreaterThanOrEqual(2);
		// Every place says its name.
		for (const p of places) expect(p.textContent.trim()).toMatch(/\p{L}{3}/u);
		expect(el.querySelector("[data-side='search'] input").placeholder).not.toBe("");
	}
});

test("Settings opens the app's Settings from both, the Crew one on its Crew page", () => {
	for (const [mode, render] of sidebars()) {
		ws.appMode = mode;
		updates.open = false;
		const button = render().querySelector("[data-side='settings']");
		expect(button.textContent.trim()).toBe("Settings");
		button.click();
		expect(updates.open).toBe(true);
		if (mode === "crew") expect(updates.section).toBe("crew");
	}
});
