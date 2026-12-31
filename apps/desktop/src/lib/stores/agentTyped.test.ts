// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Incident (2026-12-29): the owner typed `omp --resume` in a terminal and closed the app because he could not find it. The
// history had its lines; the sidebar, the Dashboard and `atlas term ls` only knew agents that Atlas itself had started.
import "../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { openAgents, pastSessions } = await import("./openAgents.ts");
const { plain, sessionName, tabName, withoutFolder } = await import("./tabName.ts");

const saved = [ws.doc.tabs, ws.doc.worktrees, ws.doc.feed, ws.titles];
afterAll(() => {
	[ws.doc.tabs, ws.doc.worktrees, ws.doc.feed, ws.titles] = saved;
	for (const id of ["t", "mine", "chat"]) delete agents.status[id];
});
beforeEach(() => {
	for (const id of ["t", "mine", "chat"]) delete agents.status[id];
	ws.titles = {};
	ws.doc.worktrees = [
		{ id: "atlas", repoId: "atlas", path: "/atlas", name: "atlas", isMain: true, branch: "main" },
		{ id: "gate", repoId: "atlas", path: "/wt/gate", name: "gate", isMain: false, branch: "feat/gate" },
	];
	ws.doc.tabs = [
		{ id: "t", worktreeId: "gate", kind: "terminal", label: "Terminal", pty: "p", createdAt: 1 },
	];
});
const says = (more) => agents.apply("t", { agent: "omp", state: "working", state_started_at: 5, ...more });

test("an agent typed in a terminal is listed, with its session's name and the worktree it works in", () => {
	expect(openAgents()).toEqual([]);
	ws.titles = { p: "\u03c0 \u28c4 \u{f046a} PORT: Fix desktop UI bugs" };
	says({ work_dir: "/atlas", last_message: "**Pronto.** Veja `a.ts`" });
	const [a, ...rest] = openAgents();
	expect(rest).toEqual([]);
	expect(a).toMatchObject({
		agent: "omp",
		state: "working",
		name: "PORT: Fix desktop UI bugs",
		at: "atlas",
		repoId: "atlas",
		said: "Pronto. Veja a.ts",
	});
	// The tab stays where the person opened it.
	expect(a.tab.worktreeId).toBe("gate");
});

// Real app, 2026-12-30: the sidebar listed "/p/t/p/work-7" while the agent was fixing the cart.
test("a title that is only the folder is no name: it is called by what it was asked", () => {
	// The last two are the shell's own, written when the person typed the command: fish's, and zsh's or bash's.
	for (const title of ["/w/gate", "~/w/gate", "\u03c0 /w/gate", "C:\\w\\gate", "omp /w/gate", "omp"]) {
		ws.titles = { p: title };
		says({ prompt: "Fix the **cart** total" });
		expect(openAgents()[0].name).toBe("Fix the cart total");
	}
	// A name with a slash in it is still a name.
	ws.titles = { p: "fix/gate" };
	expect(openAgents()[0].name).toBe("fix/gate");
});

test("without any title it is called by the agent's name, not Terminal", () => {
	says({});
	expect(openAgents()[0].name).toBe("omp");
});

test("the terminal is a plain one again when the agent leaves, and the next agent's when another comes", () => {
	says({});
	says({ state: "idle", ended: true });
	expect(openAgents()).toEqual([]);
	expect(ws.tab("t").agent).toBeUndefined();
	says({ agent: "claude", state: "idle" });
	expect(openAgents().map((a) => a.agent)).toEqual(["claude"]);
});

test("a tab Atlas opened for an agent stays the agent's after it left: its Restart continues the session", () => {
	ws.doc.tabs = [
		{ id: "mine", worktreeId: "gate", kind: "terminal", label: "omp", agent: "omp", pty: "q", createdAt: 1 },
	];
	agents.apply("mine", { agent: "omp", state: "idle", ended: true });
	expect(ws.tab("mine").agent).toBe("omp");
});

test("a project chat is an open agent too", () => {
	ws.doc.tabs = [
		{
			id: "chat",
			worktreeId: "gate",
			kind: "chat",
			label: "omp",
			agent: "omp",
			conversation: "c",
			createdAt: 1,
		},
	];
	expect(openAgents().map((a) => [a.tab.id, a.at])).toEqual([["chat", "gate"]]);
});

test("the history has one line for each session that is over, and none for one that goes on in another tab", () => {
	says({ session_id: "s1" });
	const e = (ts, tabId, session, state) => ({ ts, tabId, session, state, agent: "omp", worktreeId: "gate" });
	const feed = [
		e(6, "t", "s1", "working"),
		e(5, "closed", "s1", "working"),
		e(4, "old", "s2", "done"),
		e(3, "old", "s2", "working"),
		e(2, "older", undefined, "done"),
	];
	expect(pastSessions(feed, openAgents()).map((x) => x.ts)).toEqual([4, 2]);
});

test("a name and a last word lose the agent's signs, never the person's text", () => {
	expect(sessionName("\u2733 Fix login")).toBe("Fix login");
	expect(sessionName("~/P/c/atlas")).toBe("~/P/c/atlas");
	expect(plain("## Done\nSee [the docs](https://x.y) for `snake_case`\n\n- one")).toBe(
		"Done See the docs for snake_case one",
	);
});

// The same terminal was "Terminal" in the sidebar and "/p/t/shop" in the tab strip: nobody could tell they were one.
test("a title that is only the folder is no name, and the command that runs there is", () => {
	const at = ["/private/tmp/shop", undefined];
	expect(withoutFolder("/p/t/shop", at)).toBe("");
	expect(withoutFolder("vim /p/t/shop", at)).toBe("vim");
	expect(withoutFolder("C:\\work\\shop", ["C:\\work\\shop"])).toBe("");
	expect(withoutFolder("/p/t/shop/api", at)).toBe("/p/t/shop/api");
	expect(withoutFolder("make release", at)).toBe("make release");
});

test("a tab has one name wherever it is said: the person's, the session's, else the agent's", () => {
	const [typed] = ws.doc.tabs;
	const name = () => [tabName(ws.doc.tabs[0]), openAgents()[0].name];
	says({ title: "Fix login" });
	expect(name()).toEqual(["Fix login", "Fix login"]);
	ws.doc.tabs = [{ ...typed, customLabel: true, label: "mine" }];
	expect(name()).toEqual(["mine", "mine"]);
	ws.doc.tabs = [typed];
});
