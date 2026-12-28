// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The contract's pieces that were missing: the silent card, before and after in a narrow pane, "Keep steps open". */
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";

// The viewer learns its width from a ResizeObserver: a narrow one, told as soon as it is watched.
const realRO = globalThis.ResizeObserver;
const realWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
globalThis.ResizeObserver = class {
	constructor(cb) {
		this.cb = cb;
	}
	observe(target) {
		if (target.classList.contains("stage")) this.cb([{ target }]);
	}
	unobserve() {}
	disconnect() {}
};
Object.defineProperty(HTMLElement.prototype, "clientWidth", {
	configurable: true,
	get() {
		return this.classList.contains("stage") ? 420 : 0;
	},
});
afterAll(() => {
	globalThis.ResizeObserver = realRO;
	Object.defineProperty(HTMLElement.prototype, "clientWidth", realWidth);
});

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: LiveRow } = await import("./LiveRow.svelte");
const { default: Chat } = await import("./Chat.svelte");
const { STATES } = await import("./gallery/states.ts");

let done;
afterEach(() => {
	done?.();
	done = undefined;
	localStorage.clear();
	document.body.innerHTML = "";
});
function show(component, props) {
	const view = mount(component, { target: document.body, props });
	done = () => unmount(view);
	flushSync();
}
const button = (name) =>
	[...document.querySelectorAll("button")].find(
		(b) => b.textContent.trim() === name || b.getAttribute("aria-label") === name,
	);
const press = (el) => (el.click(), flushSync());

test("five silent minutes turn the live row into a card with the ways out", () => {
	const took = [];
	show(LiveRow, {
		live: { kind: "working", since: Date.now() - 310_000, engine: "omp" },
		onterminal: () => took.push("terminal"),
		onstop: () => took.push("stop"),
	});
	press(button("Terminal"));
	press(button("Stop"));
	expect(took).toEqual(["terminal", "stop"]);
});

test("a minute of silence is only said", () => {
	show(LiveRow, {
		live: { kind: "working", since: Date.now() - 60_000 },
		onterminal: () => {},
		onstop: () => {},
	});
	expect(document.querySelector("button")).toBeNull();
});

test("in a narrow pane before and after is one picture at a time, and holding B shows the other", async () => {
	const pictured = STATES["pictures-done"]();
	show(Chat, pictured);
	await tick();
	press(document.querySelector("button.picture"));
	await tick();
	press(button("Before and after"));
	const captions = () => [...document.querySelectorAll("figcaption")].map((f) => f.textContent);
	expect(captions()).toHaveLength(1);
	const shown = captions()[0];
	press(button("Before and after"));
	const viewer = document.querySelector("[role=dialog]");
	const key = (type) => (
		viewer.dispatchEvent(new KeyboardEvent(type, { key: "b", bubbles: true, cancelable: true })),
		flushSync()
	);
	const resting = captions()[0];
	key("keydown");
	expect(captions()).toEqual([shown]);
	expect(shown).not.toBe(resting);
	key("keyup");
	expect(captions()).toEqual([resting]);
});

test("Keep steps open leaves a finished turn's steps in sight", async () => {
	const { prefs } = await import("./prefs.svelte.ts");
	show(Chat, STATES.done());
	await tick();
	expect(document.querySelector("button.fold")).not.toBeNull();
	prefs.keepOpen = true;
	flushSync();
	await tick();
	expect(document.querySelector("button.fold")).toBeNull();
	expect(document.body.textContent).toContain("Read 3 files");
	prefs.keepOpen = false;
});

test("a held call shows its command or what it reads, not the engine's JSON", async () => {
	const { readableInput } = await import("./tools.ts");
	expect(readableInput({ command: "bun test src/cart", description: "Run the tests" })).toBe(
		"bun test src/cart",
	);
	expect(readableInput({ file_path: "src/cart.ts", old_string: "a" })).toBe("src/cart.ts");
	expect(readableInput({ url: "https://example.com" })).toBe("https://example.com");
	expect(readableInput({ first: 1, second: "x" })).toBe('{\n  "first": 1,\n  "second": "x"\n}');
});
