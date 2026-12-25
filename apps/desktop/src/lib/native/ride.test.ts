// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { createNativeSurface } from "./surface.ts";
import { carve, holeCount, resetHoles, setHole } from "./ground.ts";
import { markRide, unmarkRide } from "./ride.ts";

// Incident (#1466): a two-finger swipe parked every terminal, so it was an empty pane while it slid. A terminal in a
// sliding page now stays on screen: the page sends its resting rect once, with its place in the slide, and Rust moves
// its layer on each tick of the engine.

const BODY = { x: 100, y: 50, w: 800, h: 600 };
const box = (r) => () => new DOMRect(r.x, r.y, r.w, r.h);
/** `.body` > `.pane` > slot; the pane slid by `tx` px. */
function pane(tx, hidden = false) {
	const body = document.createElement("div");
	body.getBoundingClientRect = box(BODY);
	const el = document.createElement("div");
	el.className = hidden ? "pane hidden" : "pane";
	el.style.transform = tx ? `translate3d(${tx}px,0,0)` : "";
	const slot = document.createElement("div");
	slot.getBoundingClientRect = () =>
		new DOMRect(BODY.x + parseFloat(el.style.transform.slice(12) || "0"), BODY.y, BODY.w, BODY.h);
	el.append(slot);
	body.append(el);
	document.body.append(body);
	return { el, slot };
}
let surfaces = [];
function surface(slot, over = {}) {
	const calls = [];
	const s = createNativeSurface({
		kind: "fake",
		id: `r${surfaces.length}`,
		slot: () => slot,
		visible: () => true,
		rides: true,
		open: async (rect, shown) => void calls.push(["open", rect.x, shown]),
		place: async (rect, shown, ride) => void calls.push(["place", rect.x, shown, ride]),
		release: async () => {},
		...over,
	});
	surfaces.push(s);
	return { s, calls };
}
afterEach(async () => {
	await Promise.all(surfaces.map((s) => s.dispose()));
	surfaces = [];
	document.body.innerHTML = "";
	resetHoles();
});

const RIDE = { zone: "tab", id: "g1", seq: 3, offset: 0 };

test("a terminal in a sliding pane stays shown, at its resting rect, with its place in the slide", async () => {
	const { el, slot } = pane(-200);
	const { s, calls } = surface(slot);
	el.setAttribute("data-swiping", "");
	markRide(el, RIDE);
	await s.sync();
	const [, x, shown, ride] = calls.at(-1);
	expect([x, shown]).toEqual([BODY.x, true]);
	expect(ride).toEqual({ ...RIDE, clip: { x: BODY.x, y: BODY.y, w: BODY.w, h: BODY.h } });
});

test("the incoming terminal is shown although its tab is not the active one yet, and opened parked", async () => {
	const { el, slot } = pane(600, true);
	const { s, calls } = surface(slot, { visible: () => false });
	markRide(el, { ...RIDE, offset: 1 });
	await s.sync();
	expect(calls[0]).toEqual(["open", BODY.x, false]);
	expect(calls.at(-1).slice(0, 3)).toEqual(["place", BODY.x, true]);
});

test("a hidden tab inside a sliding space stays parked", async () => {
	const layer = document.createElement("div");
	const { el, slot } = pane(0, true);
	layer.append(el.parentElement);
	document.body.append(layer);
	const { s, calls } = surface(slot, { visible: () => false });
	markRide(layer, { zone: "space", id: null, seq: 1, offset: 0 });
	await s.sync();
	expect(calls).toEqual([]);
});

test("a view that cannot ride (a browser page) is still parked", async () => {
	const { el, slot } = pane(0);
	const { s, calls } = surface(slot, { rides: false });
	await s.sync();
	el.setAttribute("data-swiping", "");
	markRide(el, RIDE);
	await s.sync();
	expect(calls.at(-1).slice(2)).toEqual([false, undefined]);
});

test("the slide over, the view is placed without a ride", async () => {
	const { el, slot } = pane(-200);
	const { s, calls } = surface(slot);
	markRide(el, RIDE);
	await s.sync();
	el.style.transform = "";
	unmarkRide(el);
	await s.sync();
	expect(calls.at(-1).slice(2)).toEqual([true, undefined]);
});

test("the holes follow the ride: a moving layer carries its own, the window's covers the strip it crosses", () => {
	document.documentElement.classList.add("ground-holes");
	const win = document.createElement("div");
	win.className = "window-ground";
	win.getBoundingClientRect = box({ x: 0, y: 0, w: 1000, h: 700 });
	const layer = document.createElement("div");
	layer.className = "space-layer";
	const ground = document.createElement("div");
	ground.className = "ground";
	ground.getBoundingClientRect = box({ x: BODY.x - 200, y: BODY.y, w: BODY.w, h: BODY.h });
	const { el, slot } = pane(0);
	layer.append(ground, el.parentElement);
	layer.getBoundingClientRect = box(BODY);
	const clip = document.createElement("div");
	clip.getBoundingClientRect = box(BODY);
	clip.append(layer);
	document.body.append(win, clip);
	layer.style.transform = "translate3d(-200px,0,0)";
	markRide(layer, { zone: "space", id: null, seq: 1, offset: 0 });
	setHole(slot, { left: 300, top: 100, right: 500, bottom: 200 });
	expect(holeCount()).toBe(1);
	// The layer's ground moved with it (-200): the hole stays where the resting slot is inside the layer (300 - 100).
	expect(ground.style.clipPath).toContain("M200 50H400V150H200Z");
	// The window's ground did not move: open across the whole strip.
	expect(win.style.clipPath).toContain("M100 100H900V200H100Z");
	document.documentElement.classList.remove("ground-holes");
});
