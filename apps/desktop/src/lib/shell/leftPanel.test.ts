// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Reported from daily use: somebody opened the search by accident and could not get back to the files. The panel had no
// way out, and closing the dock, or the app, brought the search back.
const { events } = { events: [] };
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => new Promise(() => {}), Channel: class {} }));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async () => () => {},
	emit: async () => events.push(1),
}));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Spinner", "ToggleGroup/SegmentedControl", "Button", "Button/IconButton", "Tooltip");
const { flushSync, mount, unmount } = await import("svelte");
const { docks, toggleLeftPanel, toggleDock } = await import("#lib/stores/docks.svelte.ts");
const { searchState } = await import("#lib/search/search.svelte.ts");
const { default: LeftPanelTabs } = await import("./LeftPanelTabs.svelte");
const { default: SearchPanel } = await import("#lib/search/SearchPanel.svelte");

let done = [];
const show = (Component, props = {}) => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Component, { target, props }));
	done.push(() => (unmount(app), target.remove()));
	return target;
};
beforeEach(() => Object.assign(docks, { left: true, leftPanel: "explorer" }));
afterEach(() => (done.forEach((f) => f()), (done = [])));

const press = (el, key) => {
	el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
	flushSync();
};

test("from the search, the files are one click away", () => {
	toggleLeftPanel("search");
	const el = show(LeftPanelTabs);
	const on = () => el.querySelector("[aria-checked=true]").textContent.trim();
	expect(on()).toBe("Search");
	[...el.querySelectorAll("[role=radio]")].find((b) => b.textContent.trim() === "Files").click();
	flushSync();
	expect(docks).toMatchObject({ left: true, leftPanel: "explorer" });
	expect(on()).toBe("Files");
});

test("Escape clears the query first, then goes back to what was there before the search", () => {
	docks.leftPanel = "scm";
	toggleLeftPanel("search");
	const field = show(SearchPanel, { worktreeId: "w1" }).querySelector("input");
	searchState("w1").query = "todo";
	flushSync();
	press(field, "Escape");
	expect(searchState("w1").query).toBe("");
	expect(docks.leftPanel).toBe("search");
	press(field, "Escape");
	expect(docks).toMatchObject({ left: true, leftPanel: "scm" });
});

test("a search that opened the dock closes it again with Escape, and the dock comes back with the files", () => {
	docks.left = false;
	toggleLeftPanel("search");
	press(show(SearchPanel, { worktreeId: "w2" }).querySelector("input"), "Escape");
	expect(docks.left).toBe(false);
	toggleDock("left");
	expect(docks).toMatchObject({ left: true, leftPanel: "explorer" });
});

test("the spinner of a running search has a size, and the count of the last results stays", () => {
	const s = searchState("w3");
	Object.assign(s, { query: "a", phase: "running", matches: 0, files: [] });
	const el = show(SearchPanel, { worktreeId: "w3" });
	const spinner = () => el.querySelector(".status .ca-spinner");
	// `size="small"` was invalid CSS, so the drawing grew to the width of the panel.
	expect(spinner().style.getPropertyValue("--spinner-size")).toMatch(/^\d+px$/);
	expect(el.querySelector(".status").textContent).toContain("Searching");
	Object.assign(s, { matches: 3, files: [{ path: "a.ts", matches: [] }] });
	flushSync();
	expect(spinner()).not.toBeNull();
	expect(el.querySelector(".status").textContent).toContain("3 results in 1 file");
});

test("while a pane is zoomed, a dock button brings its dock back instead of closing what was under it", () => {
	Object.assign(docks, { left: true, bottom: false, zoomed: true });
	toggleDock("left");
	expect(docks).toMatchObject({ zoomed: false, left: true });
	docks.zoomed = true;
	toggleDock("bottom");
	expect(docks).toMatchObject({ zoomed: false, left: true, bottom: true });
	toggleDock("bottom");
	expect(docks.bottom).toBe(false);
});

test("zoomed and centered panes say so and are undone one at a time", async () => {
	const { default: LayoutChip } = await import("./LayoutChip.svelte");
	Object.assign(docks, { zoomed: true, centered: true });
	const el = show(LayoutChip);
	const press = () => (el.querySelector("button").click(), flushSync());
	expect(el.textContent).toContain("Restore panes");
	press();
	expect(docks).toMatchObject({ zoomed: false, centered: true });
	expect(el.querySelector("button").getAttribute("aria-label")).toBe("Leave centered layout");
	press();
	expect(docks.centered).toBe(false);
	expect(el.querySelector("button")).toBeNull();
});

test("a hidden sidebar has a button that shows it", async () => {
	const { default: ShowSidebar } = await import("./ShowSidebar.svelte");
	docks.sidebar = false;
	const el = show(ShowSidebar);
	el.querySelector("[aria-label='Show sidebar']").click();
	flushSync();
	expect(docks.sidebar).toBe(true);
	expect(el.querySelector("button")).toBeNull();
});

test("the switch at the top of both sidebars goes to the other workspace and back, and marks the one on screen", async () => {
	const { default: SideTop } = await import("./side/SideTop.svelte");
	const { ws } = await import("#lib/stores/workspace.svelte.ts");
	ws.appMode = "crew";
	const el = show(SideTop, { placeholder: "Filter", jumpLabel: "Search", onjump: () => {} });
	const [projects, crewSeg] = el.querySelectorAll("[data-side='switch'] button");
	expect(crewSeg.getAttribute("aria-current")).toBe("page");
	projects.click();
	flushSync();
	expect(ws.appMode).toBe("ide");
	expect(projects.getAttribute("aria-current")).toBe("page");
	crewSeg.click();
	expect(ws.appMode).toBe("crew");
});
