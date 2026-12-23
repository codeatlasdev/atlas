// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Tooltip");

const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: SpaceDots } = await import("./SpaceDots.svelte");

// #1439: the squares under the sidebar showed initials only; finding a project took hovering them one by one.
test("every project square has its name written with it", () => {
	const before = store.projects;
	store.projects = ["atlas-web", "api"].map((name) => ({ id: name, name, root: `/p/${name}`, kind: "git" }));
	const target = document.createElement("div");
	const app = flushSync(() => mount(SpaceDots, { target }));
	try {
		const shown = [...target.querySelectorAll("[role=tab]")].map((t) => t.textContent.trim());
		expect(shown).toEqual([expect.stringMatching(/ api$/), expect.stringMatching(/ atlas-web$/)]);
	} finally {
		unmount(app);
		store.projects = before;
	}
});
