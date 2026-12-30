// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { inLocale } from "../../../test/locale.ts";
import { tauriMock } from "../../../test/tauri.ts";

// Flow audit, row 11: the bell and the system banner said "Needs you" and "Done" in every language, and the warning
// colour compared that English string.
const banners = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => void (cmd === "agent_notify" && banners.push(a.body)),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");

const saved = [ws.doc.tabs, ws.doc.worktrees, ws.pushFeed];
const { focused, notify } = agents;
ws.pushFeed = () => {};
afterAll(() => {
	[ws.doc.tabs, ws.doc.worktrees, ws.pushFeed] = saved;
	agents.inbox = [];
	Object.assign(agents, { focused, notify });
	delete agents.status.n1;
});

test("a chat tells only a person who is not looking at it", () => {
	ws.doc.worktrees = [{ id: "shop", repoId: "shop", path: "/shop", name: "shop", isMain: true }];
	const tab = { id: "c1", worktreeId: "shop", groupId: "g", kind: "chat", agent: "claude" };
	ws.doc.tabs = [tab];
	const { group } = ws;
	const { view, selected } = { view: ws.view, selected: ws.doc.selected };
	ws.group = () => ({ activeTab: "c1" });
	ws.view = "worktree";
	ws.doc.selected = "shop";
	agents.inbox = [];
	banners.length = 0;
	agents.notify = { enabled: true, sound: false, suppressWhenFocused: false };
	try {
		agents.focused = true;
		agents.chatNotice(tab, "claude", "finished", "Done.");
		expect([agents.inbox.length, banners.length]).toEqual([0, 0]);
		agents.focused = false;
		agents.chatNotice(tab, "claude", "asks", "Which?");
		agents.chatNotice(tab, "claude", "decision", "Bash");
		agents.chatNotice(tab, "claude", "finished", "Done.");
		expect(banners).toEqual(["Asks you a question", "Needs your decision", "Done."]);
		expect(agents.inbox.map((n) => n.tabId)).toEqual(["c1", "c1", "c1"]);
	} finally {
		ws.group = group;
		ws.view = view;
		ws.doc.selected = selected;
		agents.inbox = [];
		banners.length = 0;
	}
});

test("an inbox entry is a state, read in the language on screen", async () => {
	ws.doc.worktrees = [{ id: "shop", repoId: "shop", path: "/shop", name: "shop", isMain: true }];
	ws.doc.tabs = [{ id: "n1", worktreeId: "shop", kind: "terminal", agent: "omp" }];
	agents.focused = false;
	agents.notify = { enabled: true, sound: false, suppressWhenFocused: true };
	await inLocale("pt-BR", () => {
		for (const state of ["working", "waiting", "working", "done"])
			agents.apply("n1", { state, agent: "omp" });
		expect(banners).toEqual(["Esperando por você", "Tarefa concluída"]);
	});
	expect(agents.inbox.map((n) => [n.state, agents.inboxBody(n)])).toEqual([
		["done", "Done"],
		["needs_you", "Waiting for you"],
	]);
});
