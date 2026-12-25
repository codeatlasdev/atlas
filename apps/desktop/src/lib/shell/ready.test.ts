// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, jest, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// L5-001: the desktop said "Atlas could not display its window" 30 s after load while the page was still reading
// projects. What Rust hears from the page is the contract: "still loading" until it is ready, then only "ready".
// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
const calls = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: (cmd) => (calls.push(cmd), Promise.resolve(null)),
	SERIALIZE_TO_IPC_FN: Symbol("ipc"),
	Channel: class {},
	Resource: class {},
	convertFileSrc: (p) => p,
	transformCallback: () => 0,
}));
const { flushSync } = await import("svelte");
const { startReadyGate, ALIVE_EVERY_MS } = await import("./ready.svelte.ts");
const { store } = await import("../stores/projects.svelte.ts");
const { themes } = await import("../stores/theme.svelte.ts");
const { ws } = await import("../stores/workspace.svelte.ts");

const was = [themes.ready, store.loaded, ws.loaded];
let stop;
beforeEach(() => {
	calls.length = 0;
	themes.ready = store.loaded = ws.loaded = false;
	jest.useFakeTimers();
});
afterEach(() => {
	stop();
	jest.useRealTimers();
	[themes.ready, store.loaded, ws.loaded] = was;
});

const count = (cmd) => calls.filter((c) => c === cmd).length;

test("a page that is still loading keeps saying so, and stops once it is ready", () => {
	stop = startReadyGate();
	flushSync();
	jest.advanceTimersByTime(ALIVE_EVERY_MS * 8);
	expect(count("app_loading")).toBe(8);
	expect(count("app_ready")).toBe(0);
	themes.ready = store.loaded = ws.loaded = true;
	flushSync();
	jest.advanceTimersByTime(ALIVE_EVERY_MS * 8);
	expect(count("app_ready")).toBe(1);
	expect(count("app_loading")).toBe(8);
});
