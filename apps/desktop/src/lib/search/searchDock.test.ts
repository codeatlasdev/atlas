// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("DropdownMenu", "DropdownMenu/DropdownMenuItem", "DropdownMenu/DropdownMenuSeparator");
const { flushSync, mount, unmount } = await import("svelte");
const { default: SearchDock } = await import("./SearchDock.svelte");
const panel = await import("./SearchPanel.svelte");

test("what is typed before the panel's code arrives is in the panel, with the caret after it", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const arrives = Promise.withResolvers();
	const app = flushSync(() =>
		mount(SearchDock, { target, props: { worktreeId: "w-late", load: () => arrives.promise } }),
	);
	try {
		const early = target.querySelector('input[aria-label="Search query"]');
		expect(document.activeElement).toBe(early);
		early.value = "needle";
		early.dispatchEvent(new Event("input", { bubbles: true }));
		arrives.resolve(panel);
		await until(
			() => target.querySelector(".search input") !== early && target.querySelector(".search input"),
			"the panel",
		);
		const input = target.querySelector(".search input");
		expect(input.value).toBe("needle");
		expect(document.activeElement).toBe(input);
		// Selected text would be replaced by the next key.
		expect([input.selectionStart, input.selectionEnd]).toEqual([6, 6]);
	} finally {
		unmount(app);
		target.remove();
	}
});
