// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// Regression #1525: after a first load that failed, the engine has no document and `reload()` does nothing, so Retry
// looked dead. The real tab; the native view is the calls it is sent.
const calls: [string, Record<string, unknown>][] = [];
let page: (e: { payload: unknown }) => void;
tauriMock("@tauri-apps/api/core", () => ({ invoke: async (cmd, args) => void calls.push([cmd, args]) }));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, fn) => {
		if (name === "browser://b1") page = fn;
		return () => {};
	},
}));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("DropdownMenu", "DropdownMenu/DropdownMenuItem");
const { flushSync, mount, unmount } = await import("svelte");
const { default: BrowserTab } = await import("./BrowserTab.svelte");

let app;
afterAll(() => {
	if (app) unmount(app);
	document.body.innerHTML = "";
});

test("Retry after a first load that failed goes to the address again", async () => {
	const tab = { id: "b1", kind: "browser", worktreeId: "w", url: "http://localhost:1/" };
	app = mount(BrowserTab, { target: document.body, props: { tab, visible: true } });
	await until(() => page, "the tab listens");
	const url = "http://localhost:1/";
	page({ payload: { event: "nav", url } });
	page({ payload: { event: "fail", url, code: -1004, domain: "NSURLErrorDomain", message: "x" } });
	flushSync();
	calls.length = 0;
	[...document.querySelectorAll("button")]
		.find((b) => b.textContent.trim() === m.common_action_retry())
		.click();
	await until(() => calls.some(([c]) => c === "browser_navigate" || c === "browser_nav"), "a load");
	expect(calls.find(([c]) => c === "browser_navigate" || c === "browser_nav")).toEqual([
		"browser_navigate",
		{ tab: "b1", url },
	]);
});
