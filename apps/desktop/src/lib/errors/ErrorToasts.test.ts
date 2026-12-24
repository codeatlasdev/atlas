// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, jest, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// UX audit row 9: an error card went away under the pointer that was reading it, and every new or repeated error
// restarted the other cards' time, so they piled up during an outage.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { flushSync, mount, unmount } = await import("svelte");
const { errors } = await import("./errors.svelte.ts");
// Reduced motion: no card animation, so unmounting mid-transition has nothing to abort under happy-dom.
const media = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	media: q,
	addEventListener() {},
	removeEventListener() {},
});
afterAll(() => void (window.matchMedia = media));
const { default: ErrorToasts } = await import("./ErrorToasts.svelte");

let app;
let target;
const report = (message) => ({ where: "x", message, origin: "error" });
const push = (id) => (errors.toasts.push({ id, report: report(`boom ${id}`), repeats: 0 }), flushSync());
const shown = () => errors.toasts.map((t) => t.id);
const card = (id) => document.querySelector(`[data-corner-card="error:${id}"] .card`);
const run = (ms) => (flushSync(), jest.advanceTimersByTime(ms), flushSync());

beforeEach(() => {
	jest.useFakeTimers();
	errors.toasts = [];
	target = document.createElement("div");
	document.body.append(target);
	app = flushSync(() => mount(ErrorToasts, { target }));
});
afterEach(() => {
	unmount(app);
	target.remove();
	errors.toasts = [];
	jest.useRealTimers();
});

test("another card arriving or repeating does not restart this card's time", () => {
	push(1);
	run(8_000);
	push(2);
	run(3_000);
	errors.toasts[1].repeats += 1;
	run(2_000);
	expect(shown()).toEqual([2]);
});

test("a card under the pointer or with focus stays; it goes once it is left", () => {
	push(1);
	card(1).dispatchEvent(new MouseEvent("mouseenter"));
	run(60_000);
	expect(shown()).toEqual([1]);
	card(1).dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
	card(1).dispatchEvent(new MouseEvent("mouseleave"));
	run(60_000);
	expect(shown()).toEqual([1]);
	card(1).dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
	run(13_000);
	expect(shown()).toEqual([]);
});
