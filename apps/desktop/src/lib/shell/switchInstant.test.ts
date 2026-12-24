// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Incident (2026-12-23, "the terminal blinks, goes empty and comes back"): a switch by click or keyboard played the
// pager's slide, and native views cannot follow it: the terminal was empty for the whole 360 ms. Only a swipe slides
// (the finger drives it), with reduce motion or without.
const invoked: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => (invoked.push(cmd), cmd === "swipe_native" ? true : null),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { initNativeSwipe, stopNativeSwipe } = await import("./nativeSwipe.ts");
const { spacePager } = await import("./pager.ts");
const { shell } = await import("./shell.svelte.ts");

const internals = window.__TAURI_INTERNALS__;
window.__TAURI_INTERNALS__ = {};
afterAll(() => (window.__TAURI_INTERNALS__ = internals));

const media = window.matchMedia;
afterAll(() => (window.matchMedia = media));

for (const reduced of [false, true]) {
	test(`with reduce motion ${reduced ? "on" : "off"}: a click switches at once, a swipe still slides`, async () => {
		window.matchMedia = (q: string) => ({ ...media(q), matches: q.includes("reduce") ? reduced : !reduced });
		await initNativeSwipe();
		const layers: Record<string, HTMLElement> = {};
		const entered: string[] = [];
		const commit = shell.commitSpace;
		shell.commitSpace = (id) => entered.push(id);
		// the pager as the page attaches it
		const detach = spacePager.attach({
			layer: (id) => (layers[id] ??= document.createElement("div")),
			width: () => 1000,
			ids: () => [shell.activeId ?? "here", "there"],
			active: () => shell.activeId ?? "here",
			commit: (id) => shell.commitSpace(id),
			moving: () => {},
			flush: async () => {},
		});
		invoked.length = 0;
		shell.switchTo("there");
		for (let i = 0; i < 5; i++) await Promise.resolve();
		expect(entered).toEqual(["there"]);
		expect(invoked.filter((c) => c.startsWith("swipe"))).toEqual([]);
		expect(Object.values(layers).map((l) => l.style.transform)).toEqual([]);
		// what the engine sends for a swipe moves the layers whatever the setting, as before
		spacePager.frame({ zone: "space", seq: 1, amount: 0.25, stage: "track" });
		expect(layers[shell.activeId ?? "here"].style.transform).toBe("translate3d(-250px,0,0)");
		detach();
		shell.commitSpace = commit;
		stopNativeSwipe();
	});
}
