// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Regression #1525: the pane is one scroller for every page, so a page opened from a scrolled one opened already
// scrolled. The real dialog; the pages themselves do not matter here.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
const { mockModule } = await import("../../../test/mockModule.ts");
await mockModule("#lib/settings/PageGate.svelte", () => ({ default: () => {} }), { real: false });
await mockModule(
	new URL("./settings/pageComponents.ts", import.meta.url).pathname,
	() => ({ PAGE_COMPONENTS: {} }),
	{ real: false },
);
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Dialog", "Button/IconButton", "Tabs", "Tabs/TabsList", "Tabs/TabsTrigger", "Tabs/TabsContent");
const { flushSync, mount, unmount } = await import("svelte");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { default: Settings } = await import("./Settings.svelte");

let app;
afterAll(() => {
	if (app) unmount(app);
	updates.open = false;
	updates.section = "general";
	document.body.innerHTML = "";
});
const settle = async () => (flushSync(), await new Promise((r) => setTimeout(r, 30)), flushSync());

test("another page of Settings opens at its top", async () => {
	updates.open = true;
	updates.section = "general";
	app = mount(Settings, { target: document.body });
	await settle();
	const pane = document.querySelector(".pane");
	pane.scrollTop = 300;
	updates.select({ section: "appearance" });
	await settle();
	expect(pane.scrollTop).toBe(0);
});
