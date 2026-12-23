// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// Listing every delete and reset of the desktop (flow audit): "Reset all" threw away every custom shortcut, and a
// shortcut's ✕ removed it, with no way back.
let stored;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		if (cmd === "settings_patch") stored = JSON.parse(JSON.stringify(a.patch.keymap));
		return cmd === "settings_patch" ? { keymap: stored } : null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button");
const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount } = await import("svelte");
const { bindKey, keymap } = await import("#lib/keymap.svelte.ts");
const { default: ShortcutSettings } = await import("./ShortcutSettings.svelte");

let app;
afterEach(() => {
	if (app) unmount(app);
	keymap.user = {};
	document.body.innerHTML = "";
});

test("Reset all can be undone", async () => {
	await bindKey("test.command", "cmd-j");
	const mine = { ...keymap.user };
	app = mount(ShortcutSettings, { target: document.body });
	flushSync();
	const info = spyOn(toast, "info");
	[...document.querySelectorAll("button")]
		.find((b) => b.textContent.trim() === m.settings_general_shortcut_reset_all_to_defaults())
		.click();
	await until(() => info.mock.calls.length, "a toast with Undo");
	expect(stored).toEqual({});
	info.mock.calls[0][1].action.onClick();
	await until(() => Object.keys(stored).length, "back");
	expect(stored).toEqual(mine);
	info.mockRestore();
});
