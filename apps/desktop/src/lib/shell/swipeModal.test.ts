// @ts-nocheck bun test runtime types are not part of the app tsconfig
// With Settings (or any modal) open, a two-finger swipe still switched the project or went back behind it: the native
// engine hit-tests the zones the page told it about, and it sees the trackpad before the webview does, so the modal's
// inert page stops nothing. A modal must take the zones away, and the DOM recognizer must not commit either.
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const pushes = [];
let native = true;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "swipe_native") return native;
		if (cmd === "swipe_zones") pushes.push(args);
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const swipeNative = await import("#lib/shell/nativeSwipe.ts");
const { startModalWatch } = await import("#lib/modalOpen.ts");
const { swipe } = await import("#lib/shell/swipe.ts");

const hadTauri = "__TAURI_INTERNALS__" in window;
window.__TAURI_INTERNALS__ ??= {};
const stopWatch = startModalWatch();
afterAll(() => {
	stopWatch();
	swipeNative.stopNativeSwipe();
	if (!hadTauri) delete window.__TAURI_INTERNALS__;
	document.body.innerHTML = "";
});

const modal = (on) =>
	document.dispatchEvent(new CustomEvent("layerchange", { detail: { modal: on, layers: [] } }));
const surface = () => {
	const el = document.body.appendChild(document.createElement("div"));
	el.getBoundingClientRect = () => new DOMRect(0, 0, 400, 300);
	Object.defineProperty(el, "clientWidth", { value: 400 });
	return el;
};

test("a modal takes every native swipe zone away, and closing it gives them back", async () => {
	swipeNative.stopNativeSwipe();
	await swipeNative.initNativeSwipe();
	const zone = swipeNative.registerZone(surface(), {
		zone: "space",
		can: () => true,
		onFrame() {},
		onCommit() {},
	});
	await until(() => pushes.at(-1)?.zones.length === 1, "the zone");
	modal(true);
	await until(() => pushes.at(-1).zones.length === 0, "no zone behind the modal");
	// A resize behind the modal must not tell the engine about them again.
	window.dispatchEvent(new Event("resize"));
	await new Promise((r) => setTimeout(r, 200));
	expect(pushes.at(-1).zones).toEqual([]);
	modal(false);
	await until(() => pushes.at(-1).zones.length === 1, "the zone again");
	zone.destroy();
	swipeNative.stopNativeSwipe();
});

test("the DOM recognizer does not swipe the page behind a modal", async () => {
	native = false;
	swipeNative.stopNativeSwipe();
	const el = surface();
	const ends = [];
	const action = swipe(el, { can: () => true, onEnd: (e) => ends.push(e.kind) });
	const drag = async () => {
		for (let i = 0; i < 12; i++)
			el.dispatchEvent(new WheelEvent("wheel", { deltaX: 40, deltaY: 0, cancelable: true, bubbles: true }));
		await new Promise((r) => setTimeout(r, 400));
	};
	modal(true);
	await drag();
	expect(ends).toEqual([]);
	modal(false);
	await drag();
	expect(ends).toEqual(["commit"]);
	action.destroy();
});
