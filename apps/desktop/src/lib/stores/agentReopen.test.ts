// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: opening Atlas again turned a finished agent ("done") into an idle one. After the hooks went quiet the
// state is read from the terminal title, and omp's `π > task` says "idle" for a finished turn too.
import "../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

let panes = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) =>
		cmd === "agent_status_all" ? panes : cmd === "agent_list" ? [] : cmd === "settings_get" ? {} : null,
}));
const heard = {};
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, fn) => {
		heard[name] = fn;
		return () => {};
	},
}));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ isFocused: async () => true, onFocusChanged: async () => () => {} }),
}));
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");

const saved = [ws.doc.tabs, ws.doc.worktrees, ws.titles];
afterAll(() => {
	[ws.doc.tabs, ws.doc.worktrees, ws.titles] = saved;
	agents.status = {};
	agents.dispose();
});
beforeEach(() => agents.dispose());

const reopen = async (state, title) => {
	ws.doc.worktrees = [{ id: "w", repoId: "w", path: "/w", name: "w", isMain: true }];
	ws.doc.tabs = [{ id: "a1", worktreeId: "w", kind: "terminal", agent: "omp", pty: "p1" }];
	ws.titles = { p1: title };
	// What hostd kept: the hook that said so is long past.
	panes = { a1: { state, agent: "omp", updated_at: 1, state_started_at: 0 } };
	await agents.init();
	// The title the reattached terminal repeats.
	agents.fallback(ws.tab("a1"), title.includes(">") ? "idle" : "working");
	return agents.status.a1.state;
};

test("a finished or waiting agent stays so when its title only says it is not working", async () => {
	expect(await reopen("done", "π > shop-fix")).toBe("done");
	expect(await reopen("waiting", "π > shop-fix")).toBe("waiting");
});

test("a title that says it is working still wins over an old state", async () => {
	expect(await reopen("done", "π : fix the bug")).toBe("working");
});

// Codex spins its title while it loads a resumed session, then goes back to a plain one; no hook says anything.
test("a state read from a spinning title ends with the spinner", async () => {
	await reopen("idle", "π > x");
	ws.doc.tabs[0].agent = "codex";
	const title = (t) => heard["host://event"]({ payload: { ev: "pty_title", pty: "p1", title: t } });
	title("\u280b Create note | shop");
	expect(agents.status.a1.state).toBe("working");
	title("Create note | shop");
	expect(agents.status.a1.state).toBe("idle");
});

test("a plain title does not end work the hooks reported", async () => {
	await reopen("working", "π : x");
	heard["host://event"]({ payload: { ev: "pty_title", pty: "p1", title: "Create note | shop" } });
	expect(agents.status.a1.state).toBe("working");
});
