// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Incident (2026-12-23, "the terminal blinks, goes empty and comes back"): a switch by click or keyboard played the
// pager's slide, and native views cannot follow it: the terminal was empty for the whole 360 ms. Only a swipe slides
// (the finger drives it: `pager.test.ts`).
const invoked: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => (
		invoked.push(cmd),
		cmd === "swipe_native" || cmd === "swipe_go" ? true : null
	),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { initNativeSwipe, stopNativeSwipe } = await import("./nativeSwipe.ts");
const { spacePager } = await import("./pager.ts");
const { shell } = await import("./shell.svelte.ts");

const internals = window.__TAURI_INTERNALS__;
window.__TAURI_INTERNALS__ = {};
afterAll(() => (window.__TAURI_INTERNALS__ = internals));

test("a switch by click selects the space at once: no layer moves and the engine is asked for nothing", async () => {
	await initNativeSwipe();
	const layer = document.createElement("div");
	const entered: string[] = [];
	const commit = shell.commitSpace;
	shell.commitSpace = (id) => entered.push(id);
	// the pager as the page attaches it, whatever it offers the engine with
	const detach = spacePager.attach({
		layer: () => layer,
		width: () => 1000,
		ids: () => [shell.activeId ?? "here", "there"],
		active: () => shell.activeId ?? "here",
		commit: (id) => shell.commitSpace(id),
		moving: () => {},
		flush: async () => {},
		engineGo: async () => (invoked.push("swipe_go"), true),
	});
	invoked.length = 0;
	shell.switchTo("there");
	for (let i = 0; i < 5; i++) await Promise.resolve();
	expect(entered).toEqual(["there"]);
	expect(invoked).not.toContain("swipe_go");
	expect(layer.style.transform).toBe("");
	detach();
	shell.commitSpace = commit;
	stopNativeSwipe?.();
});
