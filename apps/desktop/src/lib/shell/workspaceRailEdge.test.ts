// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, jest, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// UX audit row 7: with the sidebar hidden, the left edge peeked the sidebar and then the rail's own hot zone pushed the
// whole window 72 px to the right. There the rail's hot zone is off and the peek holds the way to the crew.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { flushSync, mount, unmount } = await import("svelte");
const { docks } = await import("#lib/stores/docks.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { default: WorkspaceRail } = await import("./WorkspaceRail.svelte");

let target;
let app;
beforeEach(() => {
	jest.useFakeTimers();
	target = document.createElement("div");
	document.body.append(target);
	app = flushSync(() => mount(WorkspaceRail, { target }));
});
afterEach(() => {
	unmount(app);
	target.remove();
	docks.sidebar = true;
	ws.appMode = "ide";
	jest.useRealTimers();
});

const restAtEdge = () => {
	target.querySelector(".hot-zone").dispatchEvent(new MouseEvent("mouseenter"));
	jest.advanceTimersByTime(1000);
	flushSync();
	return target.querySelector(".rail").classList.contains("visible");
};

test("with the sidebar hidden, resting at the left edge does not push the window", () => {
	docks.sidebar = false;
	flushSync();
	expect(restAtEdge()).toBe(false);
});

test("with the sidebar pinned, or in the crew, the edge still brings the rail", () => {
	expect(restAtEdge()).toBe(true);
	unmount(app);
	docks.sidebar = false;
	ws.appMode = "crew";
	app = flushSync(() => mount(WorkspaceRail, { target }));
	expect(restAtEdge()).toBe(true);
});
