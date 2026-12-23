// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { flushSync, mount, unmount } = await import("svelte");
const { corner } = await import("#lib/shell/corner.svelte.ts");
const { default: MissingProject } = await import("./MissingProject.svelte");

// #1447: at 900 px the open Getting started card covered the last known path.
test("the Getting started card folds while a narrow missing-project screen is up", () => {
	const width = window.innerWidth;
	window.happyDOM.setViewport({ width: 900 });
	const release = corner.claim("checklist", "checklist");
	const target = document.createElement("div");
	const p = { id: "p", name: "p", root: "/gone", kind: "git", missing: "gone" };
	const app = flushSync(() => mount(MissingProject, { target, props: { p } }));
	try {
		expect(corner.plan.checklist?.collapsed).toBe(true);
		unmount(app);
		flushSync();
		expect(corner.plan.checklist?.collapsed).toBe(false);
	} finally {
		release();
		corner.reset();
		window.happyDOM.setViewport({ width });
	}
});
