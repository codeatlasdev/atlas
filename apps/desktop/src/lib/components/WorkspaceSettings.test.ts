// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { m } from "#lib/i18n/m.ts";

// Found by the menu sweep on Linux (#1438): with no linked worktree, "Scan" was enabled and a click did nothing at all.
// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "Checkbox", "Spinner", "Switch", "SettingItem");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: WorkspaceSettings } = await import("./WorkspaceSettings.svelte");

let app: Record<string, unknown> | undefined;
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	store.projects = [];
	document.body.innerHTML = "";
});

/** The Scan button of the linked-worktrees row (the orphan cleanup below has one of its own). */
function scanButton() {
	app = mount(WorkspaceSettings, { target: document.body });
	flushSync();
	return [...document.querySelector('[data-setting="ws-cleanup"]')!.querySelectorAll("button")].find(
		(b) => b.textContent!.trim() === m.settings_general_workspace_scan(),
	)!;
}

test("with no linked worktree there is nothing to scan, and the button says so by being off", () => {
	store.projects = [{ id: "a", root: "/repo" }];
	expect(scanButton().disabled).toBe(true);
});

test("a linked worktree can be scanned", () => {
	store.projects = [
		{ id: "a", root: "/repo" },
		{ id: "b", root: "/repo-b", parent: "a" },
	];
	expect(scanButton().disabled).toBe(false);
});
