// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// #1541: the tour and the welcome screen had a z-index of their own, so the corner's cards and the rail were painted
// over them and could be pressed. They are covers of the layer stack now: what was up is under them.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => (cmd === "host_call" ? { engines: {} } : {}),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Kbd", "Button", "Dialog");
const { layers } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount } = await import("svelte");
const { default: FirstRun } = await import("./FirstRun.svelte");
const { default: Tour } = await import("./Tour.svelte");

let h;
afterEach(() => {
	unmount(h);
	document.body.innerHTML = "";
});

test("the first run covers what was up", () => {
	h = flushSync(() => mount(FirstRun, { target: document.body }));
	flushSync();
	expect(layers.modalOpen).toBe(true);
});

test("the tour covers what was up", () => {
	const at = document.createElement("div");
	at.dataset.tour = "sidebar";
	at.getBoundingClientRect = () => ({ x: 10, y: 10, width: 100, height: 30, top: 10, left: 10 });
	document.body.append(at);
	h = flushSync(() => mount(Tour, { target: document.body }));
	flushSync();
	expect(layers.modalOpen).toBe(true);
});
