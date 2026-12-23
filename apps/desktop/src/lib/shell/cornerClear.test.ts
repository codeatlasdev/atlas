// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { keepClearOfCorner } from "./cornerClear.ts";
import { CORNER_ID, CORNER_MARGIN } from "./cornerStack.ts";

// The corner cards sat on the terminal's "Jump to bottom" button (bottom right of the pane) and took its clicks.
const W = 1200;
const H = 800;
const realRO = globalThis.ResizeObserver;
let column;
beforeEach(() => {
	globalThis.ResizeObserver = class {
		observe() {}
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
