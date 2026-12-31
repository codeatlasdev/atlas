// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Going to a session never starts a second agent on it: what is open is shown, what ended goes on in a chat.
import "../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

let calls = [];
let opens;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd !== "host_call") return null;
		calls.push(args);
		return args.cmd === "chat_open" ? opens() : {};
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
const { byWhen, foldersOf, goSession } = await import("./sessions.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const saved = { doc: { ...ws.doc }, projects: store.projects, selected: store.selected };
afterAll(() => {
	Object.assign(ws.doc, saved.doc);
	store.projects = saved.projects;
	store.selected = saved.selected;
	ask.current = null;
});

const HOME = "/home/ana/.atlas/worktrees/shop";
beforeEach(() => {
	calls = [];
	opens = () => ({ conversation: "new" });
	store.projects = [
		{ id: "shop", name: "shop", kind: "project", root: "/w/shop", parent: null },
		{ id: "cart", name: "cart", kind: "project", root: `${HOME}/cart`, parent: "shop" },
		{ id: "blog", name: "blog", kind: "project", root: "/w/blog", parent: null },
	];
	const at = (id, repoId, path) => ({ id, repoId, name: id, path, branch: id, isMain: id === repoId });
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {}, recentTabs: {} });
	ws.doc.worktrees = [
		at("shop", "shop", "/w/shop"),
		at("cart", "shop", `${HOME}/cart`),
		at("blog", "blog", "/w/blog"),
	];
	ws.select("cart");
});
const session = (over = {}) => ({
	agent: "claude",
	session_id: "s1",
	title: "t",
	cwd: `${HOME}/cart`,
	updated_ms: 1,
	...over,
});
const empty = () => ws.openTab("cart", { kind: "chat", label: "omp", agent: "omp", conversation: "empty" });
/** The conversations on screen; the workspace adds a tab of its own to a new group. */
const chats = () => ws.doc.tabs.filter((t) => t.kind === "chat").map((t) => t.conversation);
const opened = () => calls.filter((c) => c.cmd === "chat_open").map((c) => c.args);

test("the folders of a project are its checkout, its worktrees and those that were deleted", () => {
	expect(foldersOf("cart", "workspace")).toEqual([`${HOME}/cart`]);
	expect(foldersOf("cart", "project")).toEqual(["/w/shop", `${HOME}/cart`, HOME]);
	expect(foldersOf("cart", "all")).toEqual([]);
});

test("the list is what is open, then by day", () => {
	const now = new Date(2026, 11, 30, 9).getTime();
	const h = 3_600_000;
	const rows = [
		session({ open: { in: "terminal", state: "working" }, updated_ms: now - 90 * h }),
		session({ updated_ms: now - 8 * h }),
		session({ updated_ms: now - 10 * h }),
		session({ updated_ms: now - 34 * h }),
	];
	expect(byWhen(rows, now).map((g) => [g.when, g.rows.length])).toEqual([
		["open", 1],
		["today", 1],
		["yesterday", 1],
		["earlier", 1],
	]);
});

test("a session goes on in a chat in the place of an empty one, or beside it", async () => {
	const instead = empty();
	await goSession(session(), { worktreeId: "cart", instead });
	expect(opened()).toEqual([{ agent: "claude", cwd: `${HOME}/cart`, session_id: "s1", peek: false }]);
	expect(chats()).toEqual(["new"]);
	opens = () => ({ conversation: "other" });
	await goSession(session({ session_id: "s2", agent: "codex" }), { worktreeId: "cart" });
	expect(chats()).toEqual(["new", "other"]);
});

test("what is open is shown where it is, and nothing is started", async () => {
	const terminal = ws.openTab("shop", { kind: "terminal", label: "claude" });
	const chat = ws.openTab("blog", { kind: "chat", label: "x", agent: "omp", conversation: "c9" });
	ws.select("cart");
	await goSession(session({ open: { in: "terminal", state: "idle", pane: terminal.id } }), {
		worktreeId: "cart",
	});
	expect(ws.selected.id).toBe("shop");
	await goSession(session({ conversation: "c9" }), { worktreeId: "cart" });
	expect([ws.selected.id, ws.focusedTab("blog").id]).toEqual(["blog", chat.id]);
	expect(calls).toEqual([]);
});

test("a session of another copy of the project takes the empty chat's place and runs in its own folder", async () => {
	const instead = empty();
	await goSession(session({ cwd: "/w/shop/apps/web" }), { worktreeId: "cart", instead });
	expect(opened()[0].cwd).toBe("/w/shop");
	expect(chats()).toEqual(["new"]);
	expect(ws.selected.id).toBe("shop");
	ws.select("cart");
	opens = () => ({ conversation: "again" });
	await goSession(session({ cwd: `${HOME}/deleted`, folder_gone: true }), { worktreeId: "cart" });
	expect(opened()[1].cwd).toBe(`${HOME}/cart`);
	expect(ws.focusedTab("cart").conversation).toBe("again");
});

test("a session of another project goes on there, and the empty chat stays where it was", async () => {
	const instead = empty();
	await goSession(session({ cwd: "/w/blog" }), { worktreeId: "cart", instead });
	expect(ws.selected.id).toBe("blog");
	expect(chats()).toEqual(["empty", "new"]);
});

test("one that something else is writing in is asked about first, and a refusal opens nothing", async () => {
	const go = goSession(session({ outside: true }), { worktreeId: "cart" });
	expect(ask.current).not.toBeNull();
	ask.current.resolve(false);
	await go;
	expect(calls).toEqual([]);
	opens = () => Promise.reject("a terminal has it");
	await goSession(session(), { worktreeId: "cart" });
	expect(chats()).toEqual([]);
});
