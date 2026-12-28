// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The thread stays at its end until a person leaves it: the browser and the app move it too. */
import "../../../test/setup.ts";
import { afterEach, expect, spyOn, test } from "bun:test";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("./test/TurnsHarness.svelte");

let view;
afterEach(() => {
	unmount(view);
	document.body.innerHTML = "";
});

const turns = (n) => Array.from({ length: n }, (_, i) => ({ input: { id: `t${i}`, sent: { text: "x" } } }));

/** A scroller of 400 px whose content is as tall as the test says. */
function opened() {
	view = mount(Harness, { target: document.body, props: { turns: turns(3) } });
	flushSync();
	const el = document.querySelector("[role=log]");
	const size = { height: 1000, top: 600, client: 400 };
	Object.defineProperty(el, "scrollHeight", { get: () => size.height });
	Object.defineProperty(el, "clientHeight", { get: () => size.client });
	Object.defineProperty(el, "scrollTop", {
		get: () => size.top,
		set: (v) => (size.top = Math.max(0, Math.min(v, size.height - size.client))),
	});
	const scrolled = () => {
		el.dispatchEvent(new Event("scroll"));
		flushSync();
	};
	scrolled();
	/** More rows arrive: a reader at the end is taken along. */
	const grow = (n) => {
		size.height += 500;
		view.set(turns(n));
		flushSync();
	};
	return { el, size, scrolled, grow };
}

test("a scroll nobody asked for does not let go of the end", () => {
	const { size, scrolled, grow } = opened();
	// The pane shrank, or the content was measured again: the position is smaller and the end is not in view.
	size.height = 1400;
	size.top = 500;
	scrolled();
	grow(4);
	expect(size.top).toBe(size.height - size.client);
});

for (const [name, act] of [
	["the wheel", (el) => el.dispatchEvent(new WheelEvent("wheel", { deltaY: -100, bubbles: true }))],
	["a finger", (el) => el.dispatchEvent(new Event("touchmove", { bubbles: true }))],
	["a key", (el) => el.dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }))],
	["the scrollbar", (el) => el.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }))],
])
	test(`a scroll up by ${name} lets go`, () => {
		const { el, size, scrolled, grow } = opened();
		act(el);
		size.top = 300;
		scrolled();
		grow(4);
		expect(size.top).toBe(300);
	});

test("a row is measured before it is seen, not when an observer gets to it", () => {
	// 152 px where 48 were guessed: drawn once with the guess, the whole thread jumps on the next frame.
	const tall = spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(152);
	const never = spyOn(globalThis, "ResizeObserver").mockImplementation(function () {
		return { observe() {}, unobserve() {}, disconnect() {} };
	});
	try {
		view = mount(Harness, { target: document.body, props: { turns: turns(2) } });
		flushSync();
		const rows = () => document.querySelectorAll("[role=log] .row").length;
		const height = () => document.querySelector("[role=log] .space").style.height;
		expect(rows()).toBeGreaterThan(0);
		expect(height()).toBe(`${rows() * 152}px`);
		view.set(turns(3));
		flushSync();
		expect(height()).toBe(`${rows() * 152}px`);
	} finally {
		tall.mockRestore();
		never.mockRestore();
	}
});
