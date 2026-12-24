// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// Flow audit, row 9: "Add" on one row closed the whole dialog, losing the ticks and the scan.
const added = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		if (cmd === "projects_add") added.push(a);
		return cmd === "projects_list" ? [] : null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit("Button", "Checkbox", "Dialog", "Spinner", "Switch");
const { flushSync, mount, unmount } = await import("svelte");
const { discovery } = await import("#lib/stores/discovery.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: DiscoverDialog } = await import("./DiscoverDialog.svelte");

let app;
const run = store.run;
afterEach(() => {
	store.run = run;
	if (app) unmount(app);
	discovery.open = false;
	discovery.found = [];
	document.body.innerHTML = "";
});

test("Add on one folder keeps the dialog and its list", async () => {
	store.run = async (key) => void added.push(key);
	discovery.open = true;
	discovery.found = ["x", "y"].map((n) => ({
		path: `/code/${n}`,
		root: "/code",
		name: n,
		services: 0,
		has_config: false,
		nested: false,
	}));
	app = mount(DiscoverDialog, { target: document.body });
	flushSync();
	[...document.querySelectorAll("dialog button")]
		.find((b) => b.textContent.trim() === m.common_action_add())
		.click();
	await until(() => added.length, "added");
	flushSync();
	expect(discovery.open).toBe(true);
	expect(discovery.found).toHaveLength(2);
});
