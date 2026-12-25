// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async () => {
		throw "settings.json is read-only";
	},
}));

const { toast } = await import("@codeatlasdev/ui");
const { browserPrefs } = await import("./browser.svelte.ts");

test("a browser choice that cannot be saved says why instead of failing unhandled", async () => {
	const said = spyOn(toast, "error");
	await browserPrefs.set("system");
	expect(said.mock.calls).toEqual([["settings.json is read-only"]]);
	said.mockRestore();
});
