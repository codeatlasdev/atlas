// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Terminal / Open terminal: the pty hostd labelled with the task's pane is shown in the crewmate's own view (of the host
// that runs it) and the IDE workspace is left alone; a task with no live pty opens nothing. Real stores; only the Tauri
// boundary is scripted.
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
const { taskTerminal } = await import("#lib/crew/terminal/taskTerminal.svelte.ts");
const { openTaskTerminal } = await import("./taskOutcome.ts");

const ada = { id: "c1", name: "Ada" };
const task = { state: "running", pane: "crew:c1:t1", id: "t1" };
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

beforeEach(() => {
	ws.doc.worktrees = [{ id: "w1", repoId: "r", path: "/tmp/w", name: "w", isMain: true }];
	ws.doc.tabs = [];
	ws.doc.groups = [];
	ws.doc.layouts = {};
	ws.doc.selected = "w1";
	ws.appMode = "crew";
	ptys = [];
	taskTerminal.open = null;
});

describe("openTaskTerminal", () => {
	test("shows the pty of that task on that crew server in the crewmate's view and leaves the IDE workspace as it was", async () => {
		ptys = [pty({ pty: "other", scope: { pane_key: "crew:c1:t0" } }), pty()];
		await openTaskTerminal("ssh:crew@box", ada, task);
		const open = taskTerminal.of("ssh:crew@box", "c1");
		expect([open?.pty.pty, open?.pty.host, open?.taskId]).toEqual(["p9", "ssh:crew@box", "t1"]);
		expect(taskTerminal.of("ssh:crew@box", "c2")).toBeNull();
		expect(ws.doc.tabs).toEqual([]);
		expect(ws.doc.selected).toBe("w1");
		expect(ws.appMode).toBe("crew");
	});

	test("a pty of the same pane on another server, or one that already exited, is not the task's terminal", async () => {
		ptys = [pty({ host: "local" }), pty({ exited: { code: 0 } })];
		await openTaskTerminal("ssh:crew@box", ada, task);
		expect(taskTerminal.open).toBeNull();
		expect(ws.appMode).toBe("crew");
	});

	test("a headless engine's task has no terminal to open", async () => {
		ptys = [pty()];
		await openTaskTerminal("ssh:crew@box", { ...ada, engine: { kind: "claude" } }, task);
		expect(taskTerminal.open).toBeNull();
	});
});
