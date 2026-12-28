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

/** Rows of 152 px where 48 were guessed, and an observer that never comes. */
function tall(check) {
	const height = spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(152);
	const never = spyOn(globalThis, "ResizeObserver").mockImplementation(function () {
		return { observe() {}, unobserve() {}, disconnect() {} };
	});
	try {
		check();
	} finally {
		height.mockRestore();
		never.mockRestore();
	}
}
/** A person who scrolls with the wheel, in a pane of 600 px. */
function reader() {
	const el = document.querySelector("[role=log]");
	let top = 5000;
	Object.defineProperties(el, {
		clientHeight: { value: 600 },
		scrollHeight: { value: 200 * 152 },
		scrollTop: { get: () => top, set: (v) => (top = Math.max(0, Math.min(v, 200 * 152 - 600))) },
	});
	const to = (next) => {
		el.dispatchEvent(new WheelEvent("wheel", { deltaY: next - top, bubbles: true }));
		top = next;
		el.dispatchEvent(new Event("scroll"));
		flushSync();
	};
	to(5000);
	to(4000);
	return to;
}
const space = () => document.querySelector("[role=log] .space");

test("a row is measured before it is seen, not when an observer gets to it", () => {
	tall(() => {
		const all = 200;
		view = mount(Harness, { target: document.body, props: { turns: turns(all) } });
		flushSync();
		const drawn = document.querySelectorAll("[role=log] .row").length;
		expect(drawn).toBeGreaterThan(0);
		expect(drawn).toBeLessThan(all);
		expect(parseFloat(space().style.height)).toBeGreaterThanOrEqual(drawn * 152 + (all - drawn) * 48);
	});
});

// Seen in CI on 2026-12-28: a short conversation was drawn once with guessed heights and moved 61 px, and the end of a
// long one was cut by the 194 px its last card is taller than the guess.
test("what is drawn down to the end takes its height from its rows, never from a guess", () => {
	tall(() => {
		view = mount(Harness, { target: document.body, props: { turns: turns(3) } });
		expect(space().style.height).toBe("");
		view.set(turns(200));
		flushSync();
		const to = reader();
		to(0);
		expect(space().style.height).not.toBe("");
		to(200 * 152 - 600);
		expect(space().style.height).toBe("");
		// The rows above are the only ones that count by the guess.
		expect(parseFloat(document.querySelector("[role=log] .win").style.marginTop)).toBeGreaterThan(0);
	});
});

test("rows drawn because the reader moved are measured at once, and the reader stays where they went", () => {
	tall(() => {
		view = mount(Harness, { target: document.body, props: { turns: turns(200) } });
		flushSync();
		const to = reader();
		const height = () => parseFloat(space().style.height);
		to(0);
		const before = height();
		to(60 * 48);
		expect(height()).toBeGreaterThan(before);
		// The first row in view keeps its place: what was measured above it is added to the position.
		const at = document.querySelector("[role=log]").scrollTop;
		expect(at).toBeGreaterThanOrEqual(60 * 48);
		to(at);
		expect(document.querySelector("[role=log]").scrollTop).toBe(at);
	});
});
