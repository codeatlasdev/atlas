// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { keepClearOfCorner } from "./cornerClear.ts";
import { CORNER_ID, CORNER_MARGIN } from "./cornerStack.ts";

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

// Seen in the app on 2026-12-27: a notice sat on the Send button and the microphone of the crew chat.
test.each(["#lib/crew/chat/Composer.svelte", "#lib/components/chat/Composer.svelte"])(
	"the cards stay above the message box, also when a long message makes it taller: %s",
	async (file) => {
		const { flushSync, mount, unmount } = await import("svelte");
		const { default: Composer } = await import(file);
		let height = 90;
		const real = Element.prototype.getBoundingClientRect;
		const rect = spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function () {
			if (!this.classList.contains("composer")) return real.call(this);
			return { left: 300, right: W - 40, top: H - height, bottom: H, width: W - 340, height };
		});
		const target = document.createElement("div");
		document.body.append(target);
		const props = {
			value: "",
			draft: "",
			images: [],
			commands: [],
			files: [],
			placeholder: "Message",
			label: "Message",
			onsend: () => {},
			onstop: () => {},
		};
		const app = flushSync(() => mount(Composer, { target, props }));
		try {
			expect(cardBottom()).toBeGreaterThanOrEqual(height);
			height = 200;
			resized(target.querySelector(".composer"));
			expect(cardBottom()).toBeGreaterThanOrEqual(height);
		} finally {
			unmount(app);
			target.remove();
			rect.mockRestore();
		}
		expect(cardBottom()).toBe(CORNER_MARGIN);
	},
);
