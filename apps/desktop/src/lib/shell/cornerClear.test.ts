// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { keepClearOfCorner, makeRoomForCorner } from "./cornerClear.ts";
import { CORNER_ID, CORNER_MARGIN } from "./cornerStack.ts";

const { corner } = await import("./corner.svelte.ts");

// The corner cards sat on the terminal's "Jump to bottom" button (bottom right of the pane) and took its clicks.
const W = 1200;
const H = 800;
const realRO = globalThis.ResizeObserver;
let column;
/** What is watched for a change of size, and what to call then. */
let watched;
const resized = (el) => watched.filter((w) => w.el === el).forEach((w) => w.cb());
beforeEach(() => {
	watched = [];
	globalThis.ResizeObserver = class {
		constructor(cb) {
			this.cb = cb;
		}
		observe(el) {
			watched.push({ el, cb: this.cb });
		}
		disconnect() {}
	};
	Object.defineProperty(window, "innerWidth", { value: W, configurable: true });
	Object.defineProperty(window, "innerHeight", { value: H, configurable: true });
	column = Object.assign(document.createElement("div"), { id: CORNER_ID });
	document.body.append(column);
});
afterEach(() => {
	globalThis.ResizeObserver = realRO;
	document.body.innerHTML = "";
});

/** A button of 120×28 whose bottom right corner is at (`right`, `bottom`). */
function button(right, bottom) {
	const el = document.createElement("div");
	el.getBoundingClientRect = () => ({
		left: right - 120,
		right,
		top: bottom - 28,
		bottom,
		width: 120,
		height: 28,
	});
	document.body.append(el);
	return el;
}
/** Where the lowest card ends, from the window's bottom edge. */
const cardBottom = () =>
	Math.max(CORNER_MARGIN, parseFloat(column.style.getPropertyValue("--corner-lift")) || 0);

test("the cards start above a button that is under their column, and come down when it goes", () => {
	const el = button(W - 24, H - 20);
	const action = keepClearOfCorner(el, true);
	expect(cardBottom()).toBeGreaterThanOrEqual(H - el.getBoundingClientRect().top);
	action.update(false); // another tab is shown
	expect(cardBottom()).toBe(CORNER_MARGIN);
	action.update(true);
	action.destroy();
	expect(cardBottom()).toBe(CORNER_MARGIN);
});

test("a button the column does not reach (a pane on the left, or higher up) moves nothing", () => {
	keepClearOfCorner(button(500, H - 20), true);
	keepClearOfCorner(button(W - 24, 300), true);
	expect(cardBottom()).toBe(CORNER_MARGIN);
});

// Seen in the app on 2026-12-28: lifted above the message box, the column sat on the conversation and its cards. Real
// geometry (what moves under the person) is the gallery's `moved-by-notice`; here is where the column is sent.
/** A card of the corner, 94 tall and 320 wide, resting in the column. */
function card() {
	const slot = document.createElement("div");
	slot.setAttribute("data-corner-card", "c");
	const body = document.createElement("div");
	Object.defineProperties(slot, { offsetTop: { value: 0 }, offsetHeight: { value: 94 } });
	Object.defineProperty(body, "offsetWidth", { value: 320 });
	slot.append(body);
	column.append(slot);
	return slot;
}
/** A chat pane from `left` to `right`, under a header 90 tall. */
function pane(left, right = W) {
	const el = document.createElement("div");
	el.getBoundingClientRect = () => ({ left, right, top: 90, bottom: H, width: right - left, height: H - 90 });
	document.body.append(el);
	return el;
}
const room = (el) => parseFloat(el.style.getPropertyValue("--corner-room")) || 0;
const moved = () => window.dispatchEvent(new Event("resize"));

test("cards that would cover a chat stand at its top, in a band of its own, and give it back", () => {
	const el = pane(300);
	const action = makeRoomForCorner(el);
	expect(room(el)).toBe(0);
	const first = card();
	moved();
	expect(column.hasAttribute("data-corner-top")).toBe(true);
	expect(column.style.getPropertyValue("--corner-top")).toBe("90px");
	expect(room(el)).toBeGreaterThanOrEqual(CORNER_MARGIN + 94);
	first.remove();
	moved();
	expect(column.hasAttribute("data-corner-top")).toBe(false);
	expect(room(el)).toBe(0);
	action.destroy();
});

test("cards beside the centred conversation stay in the corner and cost it nothing", () => {
	Object.defineProperty(window, "innerWidth", { value: 2400, configurable: true });
	const el = pane(0, 2400);
	card();
	const action = makeRoomForCorner(el);
	expect(column.hasAttribute("data-corner-top")).toBe(false);
	expect(room(el)).toBe(0);
	action.destroy();
});

test("in a split, the cards go over the chat on the corner's side and the one beside it keeps its height", () => {
	const left = pane(0, 600);
	const right = pane(600);
	card();
	const actions = [makeRoomForCorner(left), makeRoomForCorner(right)];
	expect(column.style.getPropertyValue("--corner-right")).toBe("0px");
	expect(room(right)).toBeGreaterThan(0);
	expect(room(left)).toBe(0);
	for (const a of actions) a.destroy();
});

// Seen 2026-12-28 in the app: the open Getting started card kept the top third of a conversation empty.
test("a conversation the open checklist would stand on folds it to its header, and gets it back when it leaves", () => {
	const release = corner.claim("checklist", "checklist");
	const action = makeRoomForCorner(pane(300));
	try {
		expect(corner.plan.checklist.collapsed).toBe(true);
		// The person can still open it there.
		corner.toggleChecklist();
		expect(corner.plan.checklist.collapsed).toBe(false);
	} finally {
		action.destroy();
	}
	expect(corner.crowded).toBe(false);
	// Wide enough for both side by side: nothing to fold for.
	Object.defineProperty(window, "innerWidth", { value: 2400, configurable: true });
	const wide = makeRoomForCorner(pane(0, 2400));
	expect(corner.crowded).toBe(false);
	wide.destroy();
	release();
	corner.reset();
});

// Gallery, 2026-12-28: over a held permission in a low split pane a suggestion left the conversation no height at all.
test("a suggestion waits while the conversation it would stand on has no height for both", () => {
	const release = corner.claim("tip", "suggestion");
	const el = pane(300);
	const thread = document.createElement("div");
	thread.setAttribute("data-corner-scroll", "");
	let height = 400;
	Object.defineProperty(thread, "clientHeight", { get: () => height - room(el) });
	const action = makeRoomForCorner(el, false);
	expect(corner.plan.suggestion).toBe("tip");
	// The first message: the thread is there now.
	el.append(thread);
	action.update(true);
	const slot = card();
	moved();
	expect(corner.plan.suggestion).toBe("tip");
	expect(room(el)).toBeGreaterThan(0);
	// A card held for the person takes the height.
	height = 180;
	resized(thread);
	expect(corner.plan.suggestion).toBeNull();
	expect(corner.plan.queued).toEqual(["tip"]);
	// Gone from the corner, its band is back, and that alone does not bring it in again.
	slot.remove();
	resized(thread);
	expect(room(el)).toBe(0);
	expect(corner.plan.suggestion).toBeNull();
	height = 400;
	resized(thread);
	expect(corner.plan.suggestion).toBe("tip");
	action.destroy();
	release();
	corner.reset();
});
