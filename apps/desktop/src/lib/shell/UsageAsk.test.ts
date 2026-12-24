// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The one offer of the usage signal: quiet for a screen reader, and only "Turn on" turns it on.
let calls: [string, any][] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: any) => (calls.push([cmd, args]), null),
}));
const realMatchMedia = window.matchMedia;
// Reduced motion: the card's leave is immediate, so unmounting does not cancel an animation mid-way.
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	media: q,
	addEventListener() {},
	removeEventListener() {},
});
await (await import("../../../test/uiKit.ts")).useRealKit("Button");
const { flushSync, mount, unmount } = await import("svelte");
const { default: UsageAsk } = await import("./UsageAsk.svelte");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	document.body.innerHTML = "";
	calls = [];
});

afterAll(() => {
	window.matchMedia = realMatchMedia;
});

function offer() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(UsageAsk, { target }));
	done = () => unmount(app);
	flushSync();
	return (text: string) =>
		[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === text);
}

test("the offer is not announced as an alert, and saying no sends nothing", () => {
	const button = offer();
	expect(button("Turn on")).toBeDefined();
	expect(document.querySelector('[role="alert"], [role="status"]')).toBeNull();
	button("No thanks").click();
	expect(calls).toEqual([]);
});

test("Turn on turns the signal on", () => {
	offer()("Turn on").click();
	expect(calls).toEqual([["usage_set", { on: true }]]);
});
