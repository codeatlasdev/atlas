// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Terminal / Open terminal: the pty hostd labelled with the task's pane becomes a tab (of the host that runs it), and a
// task with no live pty opens nothing. Real workspace store; only the Tauri boundary is scripted.
let ptys: unknown[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => {
		if (cmd === "workspace_load") return { doc: null, recovered: null };
		if (cmd === "host_pty_list") return ptys;
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { openTaskTerminal } = await import("./taskOutcome.ts");

const ada = { name: "Ada" };
const task = { state: "running", pane: "crew:c1:t1" };
const pty = (extra = {}) => ({
	pty: "p9",
	cwd: "/w",
	argv: ["claude"],
	scope: { pane_key: "crew:c1:t1" },
	title: "",
	created_at: 1,
	exited: null,
	pid: 3,
	host: "ssh:crew@box",
	...extra,
});
const watching = () => ws.doc.tabs.filter((t) => t.watch);

beforeEach(() => {
	ws.doc.worktrees = [{ id: "w1", repoId: "r", path: "/tmp/w", name: "w", isMain: true }];
	ws.doc.tabs = [];
	ws.doc.groups = [];
	ws.doc.layouts = {};
	ws.doc.selected = "w1";
	ws.appMode = "crew";
	ptys = [];
});

describe("openTaskTerminal", () => {
	test("opens a terminal tab bound to the pty of that task on that crew server, and leaves the crew view for it", async () => {
		ptys = [pty({ pty: "other", scope: { pane_key: "crew:c1:t0" } }), pty()];
		await openTaskTerminal("ssh:crew@box", ada, task);
		expect(watching().map((t) => [t.kind, t.pty, t.watch.host])).toEqual([
			["terminal", "p9", "ssh:crew@box"],
		]);
		expect(ws.appMode).toBe("ide");
	});

	test("a pty of the same pane on another server, or one that already exited, is not the task's terminal", async () => {
		ptys = [pty({ host: "local" }), pty({ exited: { code: 0 } })];
		await openTaskTerminal("ssh:crew@box", ada, task);
		expect(watching()).toEqual([]);
		expect(ws.appMode).toBe("crew");
	});

	test("a headless engine's task has no terminal to open", async () => {
		ptys = [pty()];
		await openTaskTerminal("ssh:crew@box", { ...ada, engine: { kind: "claude" } }, task);
		expect(watching()).toEqual([]);
	});
});
