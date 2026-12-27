// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, jest, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The owner's layer rule (#1525): a toast a modal covers has its time stopped, and goes on after with what was left.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Dialog");
const { flushSync, mount, unmount } = await import("svelte");
const { corner } = await import("./corner.svelte.ts");
const { errors } = await import("#lib/errors/errors.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: ErrorToasts } = await import("#lib/errors/ErrorToasts.svelte");
const { default: ActionResultToast } = await import("#lib/panel/ActionResultToast.svelte");

const realMatchMedia = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
const current = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(store), "current");
afterAll(() => (window.matchMedia = realMatchMedia));
let done;
beforeEach(() => jest.useFakeTimers({ now: 1_000_000 }));
afterEach(() => {
	done?.();
	errors.toasts = [];
	delete store.live.shop;
	delete store.current;
	corner.reset();
	jest.useRealTimers();
	document.body.innerHTML = "";
});
const show = (C, props = {}) => {
	const app = flushSync(() => mount(C, { target: document.body, props }));
	done = () => unmount(app);
};
const pass = (s: number) => (jest.advanceTimersByTime(s * 1000), flushSync());
const cover = (on: boolean) => flushSync(() => (corner.modal = on ? document.createElement("dialog") : null));
const card = (id: string) => document.querySelector(`[data-corner-card="${id}"]`);

/** Shown for `whole` seconds: 5 s, then 60 s behind a dialog, then the rest. */
function goesOn(id: string, whole: number) {
	expect(card(id)).not.toBeNull();
	pass(5);
	cover(true);
	pass(60);
	expect(card(id)).not.toBeNull();
	cover(false);
	pass(whole - 6);
	expect(card(id)).not.toBeNull();
	pass(2);
	expect(card(id)).toBeNull();
}

test("an error toast goes on with the time it had left", () => {
	show(ErrorToasts);
	flushSync(() =>
		errors.toasts.push({ id: 7, report: { message: "x", where: "y", kind: "error" }, repeats: 0 }),
	);
	goesOn("error:7", 12);
});

test("the result of an action goes on with the time it had left", () => {
	Object.defineProperty(store, "current", { configurable: true, get: () => ({ id: "shop" }) });
	store.live.shop = {
		services: [],
		events: [],
		runs: { rev: 1, list: [{ id: 1, label: "Seed", status: "ok", end: Date.now(), lines: { items: [] } }] },
	};
	show(ActionResultToast, { project: { id: "shop" } });
	goesOn("action-result", 8);
});
