// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The first launch after #1533: `boot.rs` replays the cached variables inline on <html>, among them the field edge an
// older theme set there. Inline it beats app.css, so applying a theme has to take it away.
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));

test("applying a theme removes the field edge an older version cached on <html>", async () => {
	// Imported here, not at the top: the store must load after the Tauri mock above is in place.
	const { themes } = await import("#lib/stores/theme.svelte.ts");
	const root = document.documentElement;
	root.style.setProperty("--ca-outline-control", "#ff0000");
	await themes.setTheme({ mode: "dark" });
	expect(root.style.getPropertyValue("--ca-outline-control")).toBe("");
});
