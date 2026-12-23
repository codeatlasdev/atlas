// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import views from "../__fixtures__/project-views.json";

// A registry with the same root twice took the whole Sidebar down (`each_key_duplicate`, #1437).
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) =>
		cmd === "projects_list" ? [views.folder, views.detected, { ...views.folder, root: "/elsewhere" }] : null,
	SERIALIZE_TO_IPC_FN: Symbol("ipc"),
	Channel: class {},
	Resource: class {},
	convertFileSrc: (p: string) => p,
	transformCallback: () => 0,
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async () => () => {},
	once: async () => () => {},
	emit: async () => {},
	emitTo: async () => {},
	TauriEvent: {},
}));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { store } = await import("#lib/stores/projects.svelte.ts");

test("a list that repeats an id shows it once, the first one, and says so", async () => {
	const warn = spyOn(console, "warn").mockImplementation(() => {});
	await store.refresh();
	expect(store.projects.map((p) => [p.id, p.root])).toEqual([
		[views.folder.id, views.folder.root],
		[views.detected.id, views.detected.root],
	]);
	expect(warn.mock.calls.flat().join(" ")).toContain(views.folder.id);
	warn.mockRestore();
});
