// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, jest, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import views from "../__fixtures__/project-views.json";

// UX audit row 11: the first project list waited up to 1.5 s for the tidy (a slow SSH host), but Rust shows the window
// after 1 s (`boot.rs` SHOW_DEADLINE): it came up with skeletons and everything jumped into place.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: (cmd: string) =>
		cmd === "projects_tidy"
			? new Promise(() => {})
			: Promise.resolve(cmd === "projects_list" ? [views.folder] : null),
	SERIALIZE_TO_IPC_FN: Symbol("ipc"),
	Channel: class {},
	Resource: class {},
	convertFileSrc: (p: string) => p,
	transformCallback: () => 0,
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { store } = await import("#lib/stores/projects.svelte.ts");

afterAll(() => {
	store.dispose();
	store.projects = [];
	store.loaded = false;
	jest.useRealTimers();
});

test("a tidy that hangs does not hold the first list past the window's show deadline", async () => {
	jest.useFakeTimers();
	store.loaded = false;
	void store.init();
	// Half of boot.rs SHOW_DEADLINE, which also has to cover the page load before this.
	jest.advanceTimersByTime(500);
	for (let i = 0; i < 20; i++) await Promise.resolve();
	expect(store.loaded).toBe(true);
	expect(store.projects.map((p) => p.id)).toEqual([views.folder.id]);
});
