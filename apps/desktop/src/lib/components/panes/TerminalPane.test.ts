// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// UX audit row 1: a terminal restored at launch showed "Terminal is gone" with a Restart before the host had listed its
// terminals; pressing it killed the live process.
const calls = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => (calls.push(cmd), cmd === "host_pty_list" ? [] : null),
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { default: TerminalPane } = await import("./TerminalPane.svelte");

const target = document.createElement("div");
document.body.append(target);
let app;
afterAll(() => {
	unmount(app);
	target.remove();
	ws.ptysKnown = false;
});

test("no 'gone' banner, no Restart and no terminal before the host has listed its terminals", async () => {
	ws.ptysKnown = false;
	const t = { id: "t1", kind: "terminal", worktreeId: "w", groupId: "g", pty: "p-restored" };
	app = flushSync(() =>
		mount(TerminalPane, { target, props: { t, pty: t.pty, active: true, focused: false } }),
	);
	expect(target.textContent.trim()).toBe("");
	expect(target.querySelector("*")).toBeNull();

	await ws.syncPtys();
	flushSync();
	expect(target.textContent).toContain("Restart");
});
