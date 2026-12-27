// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// UX audit rows 4 and 5: a hidden sidebar was mounted twice (the pinned column and the edge peek). The second copy took
// over the commands and removed them when it unmounted, and both drew the delete and identity dialogs.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null, Channel: class {} }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await mockModule("@tauri-apps/api/webview", () => ({
	getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
await (await import("../../../test/uiKit.ts")).installUiKit();
await (await import("../../../test/uiKit.ts")).useRealKit("TextField");
const { flushSync, mount, unmount } = await import("svelte");
const { docks, toggleSidebar } = await import("#lib/stores/docks.svelte.ts");
const { registeredCommands } = await import("#lib/keymap.svelte.ts");
const { stopNativeSwipe } = await import("./nativeSwipe.ts");
const { default: LeftDock } = await import("./LeftDock.svelte");

const target = document.createElement("div");
document.body.append(target);
docks.sidebar = true;
const app = flushSync(() => mount(LeftDock, { target, props: {} }));
afterAll(() => {
	unmount(app);
	target.remove();
	docks.sidebar = true;
	stopNativeSwipe(); // the sidebar's swipe asked the shell; the next file starts it with its own
});

const projectCommands = () =>
	registeredCommands()
		.filter((c) => /Project/.test(c.id))
		.map((c) => c.id)
		.sort();
const sidebars = () => target.querySelectorAll("aside.sidebar");
const toggle = () => (toggleSidebar(), flushSync());

test("hiding and pinning keeps one sidebar, with its filter, its place in the list and its commands", () => {
	const aside = sidebars()[0];
	const list = aside.querySelector("nav.list");
	const field = aside.querySelector("input");
	field.value = "shop";
	field.dispatchEvent(new Event("input", { bubbles: true }));
	list.scrollTop = 40;
	const commands = projectCommands();
	expect(commands).toContain("atlas::AddProject");

	for (const pinned of [false, true, false, true]) {
		toggle();
		expect(docks.sidebar).toBe(pinned);
		expect(sidebars()).toHaveLength(1);
		// The same nodes: nothing was rebuilt, so there is no blank frame and no lost state on the way.
		expect(sidebars()[0]).toBe(aside);
		expect(aside.querySelector("nav.list")).toBe(list);
		expect(list.scrollTop).toBe(40);
		expect(field.value).toBe("shop");
		expect(projectCommands()).toEqual(commands);
		// Pinned it takes input; hidden it takes none until the peek opens.
		expect(!!aside.closest("[inert]")).toBe(!pinned);
	}
});

// UX audit row 7: the rail's edge is off while the sidebar is hidden, so the peek carries the way to the crew.
test("the hidden sidebar's panel has the way to the crew; pinned it does not repeat the rail", async () => {
	const { ws } = await import("#lib/stores/workspace.svelte.ts");
	const crew = () =>
		[...target.querySelectorAll("aside.sidebar button")].find((b) => b.textContent.includes("Atlas Crew"));
	expect(crew()).toBeUndefined();
	toggle();
	crew().click();
	expect(ws.appMode).toBe("crew");
	ws.appMode = "ide";
	toggle();
});

// UX audit row 8: the column's width and the content's margin were animated, so every frame of hide/show laid the
// content out again and native terminals re-wrapped on each step. Only the sidebar itself moves, by transform.
test("hiding the sidebar snaps the layout and slides only the panel", async () => {
	const { loadStyles, transitionsOf } = await import("../../../test/motion.ts");
	const off = await loadStyles([], [new URL("../../app.css", import.meta.url).pathname]);
	const content = Object.assign(document.createElement("main"), { className: "content" });
	target.append(content);
	const panel = target.querySelector(".peek-panel");
	for (const el of [target.querySelector(".sidebar-slot"), content])
		for (const prop of ["width", "margin"]) expect(transitionsOf(el, prop)).toEqual([]);
	expect(transitionsOf(panel, "transform").length).toBeGreaterThan(0);
	content.remove();
	off();
});

// The one sidebar is the pinned column and the peek: hidden, it must slide out from where it was, not first drop to the
// peek's place under the traffic lights.
test("hiding the sidebar keeps its place until it has slid out; pinning takes the column at once", async () => {
	const { delayOf, loadStyles } = await import("../../../test/motion.ts");
	const off = await loadStyles([], [new URL("../../app.css", import.meta.url).pathname]);
	const panel = target.querySelector(".peek-panel");
	for (const side of ["top", "bottom", "left"]) expect(delayOf(panel, side)).toBeUndefined();
	toggle();
	for (const side of ["top", "bottom", "left"]) expect(delayOf(panel, side)).toBeDefined();
	toggle();
	off();
});
