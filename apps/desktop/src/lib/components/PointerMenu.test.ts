// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";

// Incident (#64): right-click on an Explorer row opened no menu. The tree's one menu opens at the pointer through the kit's
// `anchor` prop. This runs the REAL kit DropdownMenu: if a kit upgrade changes how a menu is opened or anchored,
// right-click goes dead again and this goes red.
// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
await (
	await import("../../../test/uiKit.ts")
).useRealKit("DropdownMenu", "DropdownMenu/DropdownMenuItem", "DropdownMenu/DropdownMenuSeparator");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: PointerMenu } = await import("./PointerMenu.svelte");

// PointerMenu imports the kit by package entry; the real DropdownMenu family is what a build uses.
async function setup(items) {
	const target = document.createElement("div");
	document.body.append(target);

	const app = flushSync(() => mount(PointerMenu, { target, props: { items } }));

	return { api: app, done: () => (unmount(app), target.remove()) };
}
const menu = () => document.querySelector("[role=menu]");
const labels = () => [...document.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());
const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

test("openAt shows the items in order, with a separator only where the group changes", async () => {
	const { api, done } = await setup([
		{ label: "Open", group: 0, run() {} },
		{ label: "Rename", group: 1, run() {} },
		{ label: "Copy path", group: 1, run() {} },
		{ label: "Delete", group: 2, destructive: true, run() {} },
	]);
	expect(menu()).toBeNull();
	await api.openAt(120, 80);
	await tick();
	expect(labels()).toEqual(["Open", "Rename", "Copy path", "Delete"]);
	expect(document.querySelectorAll("[role=separator]").length).toBe(2);
	expect(document.querySelector(".ca-dropdown-item--destructive")?.textContent.trim()).toBe("Delete");
	done();
});

test("choosing an item runs it once and closes the menu", async () => {
	let ran = 0;
	const { api, done } = await setup([{ label: "Open", run: () => ran++ }]);
	await api.openAt(10, 10);
	await tick();
	document.querySelector("[role=menuitem]").click();
	await tick();
	expect(ran).toBe(1);
	await frame();
	await frame();
	expect(document.querySelector("[role=menu][data-state=open]")).toBeNull();
	done();
});

test("a second right-click on another row reopens the menu with the new items", async () => {
	const props = { items: [{ label: "A", run() {} }] };
	const target = document.createElement("div");
	document.body.append(target);
	const { proxy } = await import("svelte/internal/client");
	const p = proxy(props);
	const app = flushSync(() => mount(PointerMenu, { target, props: p }));
	await app.openAt(5, 5);
	await tick();
	expect(labels()).toEqual(["A"]);
	document.querySelector("[role=menuitem]").click();
	await tick();
	p.items = [{ label: "B", run() {} }];
	await app.openAt(9, 9);
	await tick();
	expect(labels()).toEqual(["B"]);
	unmount(app);
	target.remove();
});

// Incident (agent instance on the alpha.13 integration): a right-click while the menu was already open closed it,
// because `openAt` clicked the trigger and a trigger click toggles. Right-clicking another row must move the menu.
test("openAt while the menu is open keeps it open, at the new point", async () => {
	const { api, done } = await setup([{ label: "Open", run() {} }]);
	await api.openAt(10, 10);
	await tick();
	await frame();
	expect(menu()).not.toBeNull();
	await api.openAt(200, 120);
	await tick();
	await frame();
	expect(document.querySelector("[role=menu]"), "second right-click closed the menu").not.toBeNull();
	done();
});

// Incident (alpha.13 integration): right-click, right-click on another row, Escape left a `data-state=closed` menu
// mounted forever, painted in page flow at the Explorer's bottom-left ("ghost menu"). Closing and reopening in one
// flush left the kit's exit presence of the first menu stuck. After any sequence, at most one menu exists, and none
// once closed.
test("reopening and then closing leaves no menu mounted", async () => {
	const { api, done } = await setup([{ label: "Open", run() {} }]);
	await api.openAt(10, 10);
	await tick();
	await frame();
	await api.openAt(40, 60);
	await tick();
	await frame();
	expect(document.querySelectorAll("[role=menu]").length).toBe(1);
	document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
	for (let i = 0; i < 4; i++) await frame();
	await tick();
	expect(document.querySelectorAll("[role=menu]").length, "a closed menu stayed mounted").toBe(0);
	done();
});

// Incident (#1438, alpha.31): right-click and `…` in the file tree showed no menu. The kit anchors an `anchor={x,y}` menu on a
// zero-size `position: fixed` marker rendered beside the menu. In the app that was inside the pager: `will-change: transform`
// made the marker's x/y relative to the content card (the menu 260 px off), and WebKit then treats a zero-size anchor clipped
// by `overflow: hidden` as invisible and paints nothing (`position-visibility: anchor-visible`). happy-dom does no layout, so
// this pins the condition; scripts/desktop-menu-sweep.ts measures the pixels in the real app.
test("the pointer anchor and the menu live outside whatever contains the list", async () => {
	const pane = document.createElement("div");
	pane.style.cssText = "will-change: transform; overflow: hidden";
	document.body.append(pane);
	const app = flushSync(() =>
		mount(PointerMenu, { target: pane, props: { items: [{ label: "Open", run() {} }] } }),
	);
	await app.openAt(120, 80);
	await tick();
	const point = document.querySelector(".ca-dropdown__point");
	expect(point, "no pointer anchor").not.toBeNull();
	expect(pane.contains(point), "anchor inside the transformed pane").toBe(false);
	expect(pane.contains(menu()), "menu inside the transformed pane").toBe(false);
	unmount(app);
	flushSync();
	expect(document.querySelector(".ca-dropdown__point, [role=menu]"), "left behind after unmount").toBeNull();
	pane.remove();
});

// The kit's CSS anchoring flips a menu up, never sideways: at the right edge (a file panel docked right) a menu opening
// to the right of the point runs out of the window.
test("opens to the left of a point in the right half of the window", async () => {
	const { api, done } = await setup([{ label: "Open", run() {} }]);
	await api.openAt(window.innerWidth - 40, 80);
	await tick();
	expect(menu().dataset.align).toBe("end");
	await api.openAt(40, 80);
	await tick();
	await frame();
	expect(menu().dataset.align).toBe("start");
	done();
});

// A card half below the fold gives its centre as the point: the menu opened from there ran past the window.
test("a point outside the window is brought inside it", async () => {
	const { api, done } = await setup([{ label: "Restart", run() {} }]);
	await api.openAt(window.innerWidth + 50, window.innerHeight + 55);
	await tick();
	const marker = [...document.querySelectorAll(".ca-dropdown__point")].at(-1);
	expect([
		marker.style.getPropertyValue("--ca-point-x"),
		marker.style.getPropertyValue("--ca-point-y"),
	]).toEqual([`${window.innerWidth}px`, `${window.innerHeight}px`]);
	done();
});
