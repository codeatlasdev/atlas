// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { afterAll, expect, mock, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// `workspace_load` answers `{ doc, recovered }` (crates/atlas-desktop/src/workspace.rs `WorkspaceLoad`), never null.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => (cmd === "workspace_load" ? { doc: null, recovered: null } : null),
}));
const listeners = {};
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (ev, h) => ((listeners[ev] = h), () => delete listeners[ev]),
}));
await (await import("../../../test/uiKit.ts")).installUiKit();
// Every store module that first loads while this mock is up keeps ITS `git` object after the file ends (#857:
// files.svelte.ts linked to a stub `{}` and files.test.ts's `git.files` never reached it): the stub carries the real
// `api` and `git` and replaces only `errText`.
const realApi = await import("#lib/api.ts");
await mockModule("#lib/api.ts", () => ({ ...realApi, errText: String }));
let ptyList: () => Promise<unknown[]> = async () => [];
const created = [];
const killed = [];
let nextPty = "p1";
await mockModule("#lib/host.ts", () => ({
	host: {
		ptyKill: async (pty) => void killed.push(pty),
		ptyList: () => ptyList(),
		ptyCreate: async (a) => (created.push(a), { pty: nextPty }),
	},
}));
// The real `errors` store (not a mock of it: a process-wide module mock would leak into
// errors/hostErrors.test.ts): its toasts are what a user would see.
// Stubs live only for this file: bun runs every test file in one process, so leaking the stub `document`
// broke every DOM suite that ran after this one (see test/dom-isolation.test.ts).
// Save descriptors, not values: once Svelte's client runtime is loaded, reading `globalThis.$state`
// hits its throwing getter (rune_outside_svelte), which broke CI when another suite loaded first.
const keys = ["document", "$state", "$effect"];
const saved = Object.fromEntries(keys.map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
const put = (k, value) => Object.defineProperty(globalThis, k, { value, configurable: true, writable: true });
put("document", { hasFocus: () => true });
// Runes are compiled by Svelte; plain objects are enough for the rules under test.
put("$state", (v) => v);
put(
	"$effect",
	Object.assign(() => {}, { root: (f) => f() }),
);
afterAll(() => {
	for (const k of keys) {
		if (saved[k]) Object.defineProperty(globalThis, k, saved[k]);
		else delete globalThis[k];
	}
});

const { ws } = await import("./workspace.svelte.ts");
const { docks } = await import("#lib/stores/docks.svelte.ts");
const { showTab } = await import("./openAgents.ts");
const { detach, reattach, reopenClosed } = await import("#lib/stores/closedTabs.svelte.ts");
const { restToAsk } = await import("./windows.ts");
const { resetLayout } = await import("./workspaceRepair.ts");
const { errors } = await import("#lib/errors/errors.svelte.ts");

errors.hostGraceMs = 0;

const W = "w1";
ws.doc.worktrees.push({ id: W, repoId: W, path: "/tmp/w", name: "w", isMain: true });

function fresh() {
	ws.doc.tabs = [];
	ws.doc.groups = [];
	ws.doc.layouts = {};
	ws.doc.closed = {};
	ws.doc.recentTabs = {};
	ws.select(W);
}
const order = () => ws.focusedGroup(W).order.map((id) => ws.tab(id).kind);

test("select recreates the Panel as the only, first tab", () => {
	fresh();
	expect(order()).toEqual(["services"]);
	ws.select(W);
	expect(order()).toEqual(["services"]);
});

// Seen in the real app on 2026-12-31: a new project opened on "No services yet", and the message box was nowhere.
test("a project with nothing open has no tab in front: new, after its last tab is closed, and as the app opens", () => {
	fresh();
	expect(ws.focusedTab(W)).toBeUndefined();
	const chat = ws.openTab(W, { kind: "chat", label: "a" });
	const file = ws.openTab(W, { kind: "editor", label: "b", path: "b.ts" });
	ws.closeTab(file.id);
	expect(ws.focusedTab(W).id).toBe(chat.id);
	ws.closeTab(chat.id);
	expect(ws.focusedTab(W)).toBeUndefined();
	// The Panel is a press away, and looking at the project again leaves it where the person put it.
	ws.activate(ws.tabsIn(W).find((t) => t.kind === "services").id);
	ws.select(W);
	expect(ws.focusedTab(W).kind).toBe("services");
	restToAsk(ws.doc);
	expect(ws.focusedTab(W)).toBeUndefined();
	const back = ws.openTab(W, { kind: "chat", label: "c" });
	restToAsk(ws.doc);
	expect(ws.focusedTab(W).id).toBe(back.id);
});

test("the Panel cannot be closed, even through close-all / close-others", () => {
	fresh();
	const panel = ws.tabsOf(W)[0];
	ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	ws.openTab(W, { kind: "logs", label: "Logs" });
	expect(ws.closeTab(panel.id)).toBe(false);
	for (const id of [...ws.focusedGroup(W).order]) ws.closeTab(id);
	expect(order()).toEqual(["services"]);
	ws.openTab(W, { kind: "editor", label: "b", path: "b.ts" });
	for (const id of [...ws.focusedGroup(W).order]) if (id !== ws.focusedGroup(W).activeTab) ws.closeTab(id);
	expect(order()).toEqual(["services", "editor"]);
});

test("new tabs open after the Panel and a stray Panel is pulled back first", () => {
	fresh();
	ws.focusedGroup(W).activeTab = null;
	const e = ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	expect(order()).toEqual(["services", "editor"]);
	// Panel dragged away (old document) and a duplicate appears.
	const g2 = ws.split(ws.focusedGroup(W).id, "h");
	const panel = ws.tabsOf(W).find((t) => t.kind === "services");
	panel.groupId = g2.id;
	g2.order.push(panel.id);
	ws.focusedGroup(W).order = ws.focusedGroup(W).order.filter((id) => id !== panel.id);
	ws.ensurePanel(W);
	expect(ws.tabsOf(W).filter((t) => t.kind === "services").length).toBe(1);
	const first = ws.group(ws.doc.layouts[W].first?.group ?? ws.doc.layouts[W].group);
	expect(ws.tab(first.order[0]).kind).toBe("services");
	void e;
});

test("the Panel cannot be moved or split out, and nothing lands before it", () => {
	fresh();
	const g = ws.focusedGroup(W);
	const panel = ws.tabsOf(W)[0];
	const e = ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	const other = ws.split(g.id, "h");
	ws.moveTab(panel.id, other.id);
	expect(ws.tab(panel.id).groupId).toBe(g.id);
	expect(ws.split(g.id, "v", panel.id)).toBeUndefined();
	ws.moveTab(e.id, g.id, 0);
	expect(g.order[0]).toBe(panel.id);
});

test("⌘T-style reopen restores editors in place; terminals and singletons behave", async () => {
	fresh();
	const a = ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	ws.openTab(W, { kind: "editor", label: "b", path: "b.ts" });
	ws.closeTab(a.id);
	expect(ws.doc.closed[W].length).toBe(1);
	const back = await reopenClosed(W);
	expect(back.path).toBe("a.ts");
	expect(order()).toEqual(["services", "editor", "editor"]);
	expect(ws.doc.closed[W].length).toBe(0);
	expect(await reopenClosed(W)).toBeUndefined();
	const t = await ws.newTerminal(W, { argv: ["zsh"] });
	ws.closeTab(t.id);
	const re = await reopenClosed(W);
	expect(re.kind).toBe("terminal");
	expect(re.argv).toEqual(["zsh"]);
});

// Feature (#64, "Open in terminal here"): a terminal can start in a folder of the worktree, and Restart / reopen keep it
// there instead of falling back to the worktree root.
test("a terminal opened in a subfolder spawns there and remembers it for restart and reopen", async () => {
	fresh();
	created.length = 0;
	const t = await ws.newTerminal(W, { cwd: "/repo/src/api" });
	expect(created[0].cwd).toBe("/repo/src/api");
	expect(t.cwd).toBe("/repo/src/api");
	const root = await ws.newTerminal(W);
	expect(created[1].cwd).toBe(ws.worktree(W).path);
	expect(root.cwd).toBe(ws.worktree(W).path);
	ws.closeTab(t.id);
	const back = await reopenClosed(W);
	expect(back.cwd).toBe("/repo/src/api");
});

// Feature (#64, "Open to the side"): the side group is the pane right of the focused one, created once and then reused.
test("sideGroup splits right the first time and reuses that pane afterwards", () => {
	fresh();
	const from = ws.focusedGroup(W).id;
	const first = ws.sideGroup(W);
	expect(first).not.toBe(from);
	ws.focusGroup(from);
	expect(ws.sideGroup(W)).toBe(first);
	expect(ws.doc.groups.filter((g) => g.worktreeId === W).length).toBe(2);
});

test("sideGroup never lands in the bottom dock", () => {
	fresh();
	const from = ws.focusedGroup(W).id;
	ws.doc.bottomGroup[W] = ws.newGroup(W).id;
	const side = ws.sideGroup(W);
	expect(side).not.toBe(ws.doc.bottomGroup[W]);
	expect(side).not.toBe(from);
});

test("activateNth follows the focused pane order, ⌘9 the last", () => {
	fresh();
	ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	ws.openTab(W, { kind: "logs", label: "Logs" });
	ws.activateNth(W, 1);
	expect(ws.tab(ws.focusedGroup(W).activeTab).kind).toBe("services");
	ws.activateNth(W, 9);
	expect(ws.tab(ws.focusedGroup(W).activeTab).kind).toBe("logs");
	ws.activateNth(W, 5);
	expect(ws.tab(ws.focusedGroup(W).activeTab).kind).toBe("logs");
});

test("focusedTab is a pure read: a worktree without a layout yields nothing and creates nothing (state_unsafe_mutation in $derived)", () => {
	fresh();
	ws.doc.layouts = {};
	const groups = ws.doc.groups.length;
	expect(ws.focusedTab(W)).toBeUndefined();
	expect(ws.doc.layouts[W]).toBeUndefined();
	expect(ws.doc.groups.length).toBe(groups);
	ws.select(W);
	const t = ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	expect(ws.focusedTab(W)?.id).toBe(t.id);
});

// Regression: 1.5.0-alpha.26, the tab of a terminal whose shell has no user name read "@oma:~/Projects/orbit-shop".
test("the title the host reports is shown without an empty user part", async () => {
	fresh();
	ptyList = async () => [
		{ pty: "a", title: "@oma:~/Projects/orbit-shop", exited: null },
		{ pty: "b", title: "matheus@oma:~/p", exited: null },
	];
	await ws.syncPtys();
	expect(ws.titles.a).toBe("oma:~/Projects/orbit-shop");
	expect(ws.titles.b).toBe("matheus@oma:~/p");
});

/**
 * Incident 1.5.0-alpha.5: while the local terminal host was unreachable, `host_pty_list` answered `[]`
 * and every terminal tab became "Terminal is gone" with a Restart that could not work. Now the backend
 * errors instead, and the store must keep what it knew (the terminals are very likely still alive) and
 * report the outage once.
 */
test("a failing host does not make known terminals 'gone'", async () => {
	fresh();
	ptyList = async () => [{ pty: "p1", title: "zsh", exited: null }];
	await ws.syncPtys();
	const t = ws.openTab(W, { kind: "terminal", label: "zsh" });
	t.pty = "p1";
	expect(ws.ended(t)).toBeNull();

	ptyList = async () => {
		throw "Terminal host not reachable. Terminals cannot start or reconnect until it is back.";
	};
	errors.toasts = [];
	await ws.syncPtys();
	expect(ws.ended(t)).toBeNull();
	expect(Object.keys(ws.ptys)).toEqual(["p1"]);
	expect(errors.toasts).toHaveLength(1);
	expect(ws.hostDown).toBe(true);

	ptyList = async () => [{ pty: "p1", title: "zsh", exited: null }];
	await ws.syncPtys();
	expect(ws.hostDown).toBe(false);
	// #500: the host answering again also takes the outage toast down; it said "not reachable".
	expect(errors.toasts).toHaveLength(0);
});

test("a terminal the host really dropped is still 'gone' once the host answers", async () => {
	fresh();
	ptyList = async () => [];
	const t = ws.openTab(W, { kind: "terminal", label: "zsh" });
	t.pty = "old";
	await ws.syncPtys();
	expect(ws.ended(t)).toBe("gone");
});

test("restart on a down host does not try to create a terminal on it", async () => {
	fresh();
	const t = ws.openTab(W, { kind: "terminal", label: "zsh" });
	t.pty = "p1";
	ptyList = async () => {
		throw "Terminal host not reachable.";
	};
	await ws.syncPtys();
	errors.toasts = [];
	await ws.restart(t.id);
	expect(t.pty).toBe("p1");
	expect(errors.toasts).toHaveLength(1);
});

/**
 * #500: after an update's live upgrade the app reconnected to the new host but the "Terminal host not reachable"
 * toast stayed. `host://reconnected` itself takes it down; it does not wait for the terminals to be re-read (that
 * call is held open here, as it is while a freshly started host settles).
 */
test("host://reconnected dismisses the outage toast at once", async () => {
	errors.toasts = [];
	ptyList = async () => {
		throw "Terminal host not reachable. Terminals cannot start or reconnect until it is back.";
	};
	await ws.init();
	expect(errors.toasts).toHaveLength(1);
	expect(ws.hostDown).toBe(true);

	ptyList = () => new Promise(() => {});
	listeners["host://reconnected"]({ payload: { host: "local" } });
	expect(errors.toasts).toHaveLength(0);
	ws.dispose();
});

// Incident (#289, docs/perf/linux-webkit-round2.md): `ptys`, `titles` and `exited` kept an entry for every terminal ever
// opened, 252 after a 40-minute session of opening and closing them. Closing a terminal tab kills its pty, and the host
// answers with `pty_exit` (and may send a last title) AFTER the tab is gone, so forgetting the entries at close is not
// enough: the late event used to put one back.
const live = (pty: string) => [pty in ws.ptys, pty in ws.titles, pty in ws.exited];
/** The host answers again and the workspace holds just the worktree (earlier tests left the host down and the doc replaced). */
async function up() {
	ptyList = async () => [];
	await ws.syncPtys();
	ws.titles = {};
	ws.exited = {};
	ws.upsertWorktree({ id: W, repoId: W, path: "/tmp/w", name: "w", isMain: true });
	fresh();
}

test("closing a terminal tab forgets its pty, and the host's exit event that arrives after the close does not bring it back", async () => {
	await up();
	const t = await ws.newTerminal(W, { argv: ["zsh"] });
	ptyList = async () => [{ pty: "p1", title: "zsh", exited: null }];
	await ws.syncPtys();
	ws.ptyEvent({ ev: "pty_title", pty: "p1", title: "build" });
	expect(live("p1")).toEqual([true, true, false]);

	ws.closeTab(t.id);
	expect(live("p1")).toEqual([false, false, false]);

	ws.ptyEvent({ ev: "pty_title", pty: "p1", title: "bye" });
	ws.ptyEvent({ ev: "pty_exit", pty: "p1", code: 0 });
	expect(live("p1")).toEqual([false, false, false]);

	// What is left of that pty is gone with its exit event: nothing waits in the store for it.
	ptyList = async () => [];
	await ws.syncPtys();
	expect(live("p1")).toEqual([false, false, false]);
});

test("closing many terminals leaves no entry behind, so the maps do not grow with every terminal ever opened", async () => {
	await up();
	for (let i = 0; i < 20; i++) {
		const t = await ws.newTerminal(W, { argv: ["zsh"] });
		ws.ptyEvent({ ev: "pty_title", pty: "p1", title: `t${i}` });
		ws.closeTab(t.id);
		ws.ptyEvent({ ev: "pty_exit", pty: "p1", code: 0 });
	}
	expect([Object.keys(ws.ptys), Object.keys(ws.titles), Object.keys(ws.exited)]).toEqual([[], [], []]);
});

test("a pty another tab still shows keeps its entries when one tab closes, and the exit the host reports reaches the other tab", async () => {
	await up();
	const a = await ws.newTerminal(W, { argv: ["zsh"] });
	const b = ws.openTab(W, { kind: "terminal", label: "zsh" });
	b.pty = a.pty;
	ws.ptyEvent({ ev: "pty_title", pty: "p1", title: "shared" });
	ws.closeTab(a.id);
	expect(live("p1")).toEqual([true, true, false]);
	ws.ptyEvent({ ev: "pty_exit", pty: "p1", code: 3 });
	expect(ws.ended(b)).toBe("exited");
});

// A pty that already exited has no event left to ignore, so closing its tab leaves no note behind that would wait for one:
// an event for the same id once the host no longer lists it is a new pty's and is kept.
test("closing an exited terminal leaves no note that swallows the next events of that id", async () => {
	await up();
	const t = await ws.newTerminal(W, { argv: ["zsh"] });
	ws.ptyEvent({ ev: "pty_exit", pty: "p1", code: 1 });
	ws.closeTab(t.id);
	expect(live("p1")).toEqual([false, false, false]);
	ptyList = async () => [];
	await ws.syncPtys();
	ws.ptyEvent({ ev: "pty_exit", pty: "p1", code: 2 });
	expect(ws.exited.p1).toBe(2);
});

// The Setup command's terminal is started by the backend, not by a tab of ours: its exit must still be recorded (the
// "ready in N s" toast waits for it), so events of ptys this store never closed are never dropped.
test("events of a pty the store did not close are recorded even before it is listed", () => {
	fresh();
	ws.ptyEvent({ ev: "pty_exit", pty: "setup-pty", code: 0 });
	ws.ptyEvent({ ev: "pty_title", pty: "setup-pty", title: "make" });
	expect(ws.exited["setup-pty"]).toBe(0);
	expect(ws.titles["setup-pty"]).toBe("make");
});

test("restarting a terminal forgets the old pty, and the old pty's late events do not bring it back", async () => {
	await up();
	const t = await ws.newTerminal(W, { argv: ["zsh"] });
	ws.ptyEvent({ ev: "pty_title", pty: "p1", title: "old shell" });
	nextPty = "p2";
	ptyList = async () => [{ pty: "p2", title: "zsh", exited: null }];
	await ws.restart(t.id);
	nextPty = "p1";
	expect(t.pty).toBe("p2");
	expect(live("p1")).toEqual([false, false, false]);
	ws.ptyEvent({ ev: "pty_exit", pty: "p1", code: 0 });
	expect(live("p1")).toEqual([false, false, false]);
});

test("watching a crewmate's terminal opens a tab on its pty, shows it again instead of a second tab, and never kills or restarts it", async () => {
	fresh();
	ws.view = "crew";
	killed.length = 0;
	const before = created.length;
	const p = {
		pty: "task-pty",
		cwd: "/work",
		argv: ["claude"],
		scope: {},
		title: "",
		created_at: 1,
		exited: null,
		pid: 9,
		host: "local",
	};
	const t = ws.watchPty(p, "Ada");
	expect(ws.view).toBe("worktree");
	expect(ws.tab(t.id)).toMatchObject({
		kind: "terminal",
		pty: "task-pty",
		label: "Ada",
		watch: { host: "local" },
	});
	expect(ws.focusedGroup(W).activeTab).toBe(t.id);
	expect(ws.watchPty(p, "Ada").id).toBe(t.id);
	expect(ws.tabsOf(W).filter((x) => x.pty === "task-pty")).toHaveLength(1);
	await ws.restart(t.id);
	ws.closeTab(t.id);
	expect(killed).toEqual([]);
	expect(ws.doc.closed[W] ?? []).toEqual([]);
	expect(created).toHaveLength(before);
});

// #1439: an agent that moved to another worktree is followed by taking its tab there, terminal and all.
test("a tab moves to another worktree with its terminal and that worktree is selected", () => {
	fresh();
	ws.doc.worktrees.push({ id: "w2", repoId: W, path: "/tmp/w2", name: "w2", isMain: false });
	const t = ws.openTab(W, { kind: "terminal", label: "omp", agent: "omp", pty: "p9", cwd: "/tmp/w" });
	const before = killed.length;
	ws.moveTabToWorktree(t.id, "w2");
	const moved = ws.tab(t.id);
	expect([moved.worktreeId, moved.pty, moved.cwd]).toEqual(["w2", "p9", "/tmp/w2"]);
	expect(ws.doc.selected).toBe("w2");
	expect(ws.focusedTab("w2").id).toBe(t.id);
	expect(ws.tabsOf(W).map((x) => x.id)).not.toContain(t.id);
	expect(killed.length).toBe(before);
	ws.doc.worktrees.pop();
});

// His pictures of 2026-12-31: a chat was "inside a worktree", and looking at another worktree hid it.
test("the worktrees of a project share its tabs: looking at one brings its last tab in front, or none", () => {
	fresh();
	ws.doc.worktrees.push({ id: "w2", repoId: W, path: "/tmp/w2", name: "w2", isMain: false });
	ws.doc.worktrees.push({ id: "w3", repoId: W, path: "/tmp/w3", name: "w3", isMain: false });
	const chat = ws.openTab(W, { kind: "chat", label: "main chat" });
	const a = ws.openTab("w2", { kind: "editor", label: "a", path: "a.ts" });
	const b = ws.openTab("w2", { kind: "editor", label: "b", path: "b.ts" });
	expect(ws.focusedGroup(W).order.slice(1)).toEqual([chat.id, a.id, b.id]);
	ws.activate(a.id);
	ws.select(W);
	expect(ws.focusedTab(W).id).toBe(chat.id);
	ws.select("w2");
	expect(ws.focusedTab(W).id).toBe(a.id);
	ws.select("w3");
	expect(ws.focusedTab(W)).toBeUndefined();
	// With the keys in the bottom dock, its terminal stays as it is.
	const dock = ws.bottomGroup(W);
	const term = ws.openTab("w2", { kind: "terminal", label: "t" }, dock.id);
	ws.activate(b.id);
	ws.activate(term.id);
	ws.select("w3");
	expect([ws.group(dock.id).activeTab, ws.focusedTab(W)]).toEqual([term.id, undefined]);
	ws.closeTab(term.id);
	delete ws.doc.bottomGroup[W];
	expect(ws.doc.selected).toBe("w3");
	expect(ws.tabsIn("w3")).toHaveLength(4);
	ws.doc.worktrees.length -= 2;
});

test("a click on a tab makes its worktree the one looked at; the Panel changes nothing", () => {
	fresh();
	ws.doc.worktrees.push({ id: "w2", repoId: W, path: "/tmp/w2", name: "w2", isMain: false });
	const looked = [];
	ws.onLook = (id) => looked.push(id);
	const main = ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	const other = ws.openTab("w2", { kind: "editor", label: "a", path: "a.ts" });
	expect([ws.doc.selected, looked]).toEqual(["w2", ["w2"]]);
	ws.activate(ws.tabsIn(W).find((t) => t.kind === "services").id);
	expect(ws.doc.selected).toBe("w2");
	ws.activate(main.id);
	expect(ws.doc.selected).toBe(W);
	ws.activate(other.id);
	ws.closeTab(other.id);
	expect([ws.focusedTab(W).id, ws.doc.selected]).toEqual([main.id, W]);
	ws.onLook = undefined;
	ws.doc.worktrees.pop();
});

// A finished agent notified a person who was looking at it: its pane was beside one of another worktree.
test("two worktrees side by side are both on screen, a tab behind another is not, and looking at a tab reads its news", () => {
	fresh();
	ws.view = "worktree";
	ws.doc.worktrees.push({ id: "w2", repoId: W, path: "/tmp/w2", name: "w2", isMain: false, unread: true });
	const left = ws.openTab(W, { kind: "terminal", label: "omp" });
	const right = ws.openTab("w2", { kind: "terminal", label: "claude" });
	expect([left, right].map((t) => ws.onScreen(ws.tab(t.id)))).toEqual([false, true]);
	expect(ws.worktree("w2").unread).toBe(false);
	ws.split(ws.focusedGroup(W).id, "h", right.id);
	ws.activate(left.id);
	expect([left, right].map((t) => ws.onScreen(ws.tab(t.id)))).toEqual([true, true]);
	ws.view = "crew";
	expect(ws.onScreen(ws.tab(left.id))).toBe(false);
	ws.view = "worktree";
	ws.doc.worktrees.pop();
});

/** Two copies of the project beside the main checkout; `done` takes them out again. */
const copies = () => {
	for (const id of ["w2", "w3"])
		ws.doc.worktrees.push({ id, repoId: W, path: `/tmp/${id}`, name: id, isMain: false });
	return () => (ws.doc.worktrees = ws.doc.worktrees.filter((w) => w.id === W));
};

// Review of 2026-12-31: what an agent opens through the CLI took the pane and the keys of the person typing in another copy.
test("what an agent opens in another copy of the project on screen waits behind", async () => {
	fresh();
	const done = copies();
	const mine = ws.openTab(W, { kind: "chat", label: "mine" });
	expect([ws.behind("w2"), ws.behind(W)]).toEqual([true, false]);
	const t = await ws.newTerminal("w2", { argv: ["omp"], front: !ws.behind("w2") });
	expect([ws.focusedTab(W).id, ws.doc.selected]).toEqual([mine.id, W]);
	expect(ws.focusedGroup(W).order).toEqual([
		ws.tabsIn(W).find((x) => x.kind === "services").id,
		mine.id,
		t.id,
	]);
	expect(ws.tab(t.id).groupId).toBe(ws.focusedGroup(W).id);
	done();
});

// Same review: an older file has one Panel per worktree, and closing the extra ones moved the selection back.
test("the first look at a worktree after the windows were joined stays on it, and the Panel in front stays in front", () => {
	const panel = (id, worktreeId) => ({ id, worktreeId, groupId: "g", kind: "services", label: "Panel" });
	const joined = (activeTab) => {
		fresh();
		const work = { id: "work", worktreeId: "w2", groupId: "g", kind: "editor", label: "a", path: "a.ts" };
		ws.doc.tabs = [panel("p2", "w2"), panel("p1", W), panel("p3", "w3"), work];
		ws.doc.groups = [{ id: "g", worktreeId: W, activeTab, order: ["p2", "p1", "p3", "work"] }];
		ws.doc.layouts = { [W]: { type: "leaf", group: "g" } };
		ws.doc.focusedGroup = { [W]: "g" };
		ws.doc.selected = "w2";
	};
	const done = copies();
	const looked = [];
	ws.onLook = (id) => looked.push(id);
	joined("work");
	ws.select("w3");
	expect([ws.doc.selected, looked, ws.focusedTab(W)]).toEqual(["w3", [], undefined]);
	joined("p1");
	ws.select(W);
	expect([ws.focusedTab(W).id, ws.tabsIn(W).map((t) => t.id)]).toEqual(["p1", ["p1", "work"]]);
	ws.onLook = undefined;
	done();
});

test("a copy that joins the project while it is looked at keeps its tab in front", () => {
	fresh();
	ws.openTab(W, { kind: "editor", label: "main", path: "m.ts" });
	ws.doc.worktrees.push({ id: "far", repoId: "far", path: "/tmp/far", name: "far", isMain: true });
	ws.select("far");
	ws.openTab("far", { kind: "editor", label: "one", path: "1.ts" });
	const two = ws.openTab("far", { kind: "editor", label: "two", path: "2.ts" });
	ws.openTab("far", { kind: "editor", label: "three", path: "3.ts" });
	ws.activate(two.id);
	ws.upsertWorktree({ id: "far", repoId: W, path: "/tmp/far", name: "far", isMain: false });
	expect([ws.doc.selected, ws.focusedTab(W).id]).toEqual(["far", two.id]);
	ws.doc.worktrees = ws.doc.worktrees.filter((w) => w.id !== "far");
});

test("removing a worktree takes only its tabs out of the project, and shows what is left", async () => {
	fresh();
	ws.doc.worktrees.push({ id: "w2", repoId: W, path: "/tmp/w2", name: "w2", isMain: false });
	const main = ws.openTab(W, { kind: "editor", label: "a", path: "a.ts" });
	const mine = ws.openTab(W, { kind: "editor", label: "closed", path: "closed.ts" });
	ws.closeTab(mine.id);
	const dropped = ws.openTab("w2", { kind: "editor", label: "gone", path: "gone.ts" });
	ws.closeTab(dropped.id);
	ws.openTab("w2", { kind: "editor", label: "b", path: "b.ts" });
	ws.removeWorktree("w2");
	expect(order()).toEqual(["services", "editor"]);
	expect([ws.focusedTab(W).id, ws.doc.selected]).toEqual([main.id, W]);
	expect((await reopenClosed(W)).path).toBe("closed.ts");
	expect(await reopenClosed(W)).toBeUndefined();
});

test("a closed tab comes back in the worktree it ran in", async () => {
	fresh();
	ws.doc.worktrees.push({ id: "w2", repoId: W, path: "/tmp/w2", name: "w2", isMain: false });
	const t = ws.openTab("w2", { kind: "editor", label: "b", path: "b.ts" });
	ws.closeTab(t.id);
	ws.select(W);
	expect((await reopenClosed(W)).worktreeId).toBe("w2");
	ws.doc.worktrees.pop();
});

// Incident (#1439, Linux sweep): `state_unsafe_mutation`. The command list asks for the focused editor inside a
// `$derived`; for a worktree with no layout yet the store created one (a write) while answering.
test("asking what is focused in a worktree with no layout changes nothing", () => {
	ws.doc.worktrees.push({ id: "unopened", repoId: "unopened", path: "/tmp/u", name: "u" });
	const before = [ws.doc.groups.length, Object.keys(ws.doc.layouts).length];
	expect(ws.focusedGroup("unopened")).toBeUndefined();
	expect(ws.focusedTab("unopened")).toBeUndefined();
	ws.activateNth("unopened", 1);
	ws.cycle("unopened", 1);
	expect([ws.doc.groups.length, Object.keys(ws.doc.layouts).length]).toEqual(before);
	ws.doc.worktrees = ws.doc.worktrees.filter((w) => w.id !== "unopened");
});

// The Workbench card's way out for a layout that cannot be drawn: every tab in one pane, none lost.
test("resetting a worktree's layout puts all its tabs in one pane", () => {
	const tab = (id, groupId, worktreeId = W) => ({
		id,
		groupId,
		worktreeId,
		kind: "editor",
		label: id,
		createdAt: 0,
	});
	ws.doc.tabs = [tab("a", "g1"), tab("b", "g2"), tab("c", "g3"), tab("other", "o1", "w2")];
	ws.doc.groups = [
		{ id: "g1", worktreeId: W, order: ["a"], activeTab: "a" },
		{ id: "g2", worktreeId: W, order: ["b"], activeTab: "b" },
		{ id: "g3", worktreeId: W, order: ["c"], activeTab: "c" },
		{ id: "o1", worktreeId: "w2", order: ["other"], activeTab: "other" },
	];
	ws.doc.layouts = { [W]: {}, w2: { type: "leaf", group: "o1" } };
	ws.doc.bottomGroup = { [W]: "g3" };
	resetLayout(ws.doc, W);
	const g = ws.focusedGroup(W);
	expect([g.order, g.activeTab]).toEqual([["a", "b", "c"], "a"]);
	expect(ws.doc.layouts[W]).toEqual({ type: "leaf", group: g.id });
	expect(ws.tabsOf(W).every((t) => t.groupId === g.id)).toBe(true);
	expect(ws.doc.bottomGroup[W]).toBeUndefined();
	expect(ws.group("o1").order).toEqual(["other"]);
});

// UX audit row 1: at launch `ptys` is empty until the host's first list, so every restored terminal read "gone" and its
// banner offered a Restart that killed the live process.
test("a restored terminal is not 'gone' before the host has listed its terminals", async () => {
	fresh();
	ws.ptysKnown = false;
	ws.ptys = {};
	const t = ws.openTab(W, { kind: "terminal", label: "zsh" });
	t.pty = "alive";
	expect(ws.ended(t)).toBeNull();
	ptyList = async () => {
		throw "Terminal host not reachable.";
	};
	await ws.syncPtys();
	expect(ws.ended(t)).toBeNull();
	ptyList = async () => [];
	await ws.syncPtys();
	expect(ws.ended(t)).toBe("gone");
});

// Same row, on reconnect: what was not listed before says nothing until the new list is in; a known exit stays one.
test("after a host reconnect an unlisted terminal is unknown until the new list", async () => {
	fresh();
	ptyList = async () => [{ pty: "done", title: "zsh", exited: { code: 1 } }];
	await ws.init();
	const lost = ws.openTab(W, { kind: "terminal", label: "zsh" });
	lost.pty = "later";
	const done = ws.openTab(W, { kind: "terminal", label: "zsh" });
	done.pty = "done";
	expect(ws.ended(lost)).toBe("gone");

	let answer;
	ptyList = () => new Promise((r) => (answer = r));
	listeners["host://reconnected"]({ payload: { host: "local" } });
	expect(ws.ended(lost)).toBeNull();
	expect(ws.ended(done)).toBe("exited");
	answer([{ pty: "later", title: "zsh", exited: null }]);
	await Bun.sleep(0);
	expect(ws.ended(lost)).toBeNull();
	ws.dispose();
});

// A crewmate on this computer runs in the same hostd: its terminals are not the person's (the menu bar counted them).
test("a crewmate's terminal is not one of the person's", async () => {
	ptyList = async () => [
		{ pty: "mine", title: "zsh", exited: null, scope: {} },
		{ pty: "nami", title: "crew:Nami", exited: null, scope: { pane_key: "crew:c1:t1" } },
	];
	await ws.syncPtys();
	expect(Object.keys(ws.ptys)).toEqual(["mine"]);
});

test("a new chat is the screen that asks: no tab is made, those open stay, and the dock keeps its terminal", () => {
	const kept = ws.openTab(W, { kind: "editor", label: "a.ts", path: "a.ts" });
	const dock = ws.bottomGroup(W);
	const term = ws.openTab(W, { kind: "terminal", label: "t" }, dock.id);
	ws.activate(term.id);
	const open = () => ws.doc.tabs.filter((t) => t.kind !== "services").length;
	const [tabs, asked] = [open(), ws.asked];
	ws.view = "agents";
	ws.ask(W);
	expect([ws.view, ws.focusedTab(W), open(), ws.asked]).toEqual(["worktree", undefined, tabs, asked + 1]);
	expect(ws.group(dock.id).activeTab).toBe(term.id);
	ws.activate(kept.id);
	expect(ws.focusedTab(W).id).toBe(kept.id);
	ws.closeTab(kept.id);
	ws.closeTab(term.id);
	delete ws.doc.bottomGroup[W];
});

// The owner's recording (alpha.36): a row "Terminal" was chosen, the path in the header said Terminal, the panes kept
// the chat and no tab strip had it. The terminal was in the bottom dock, which was hidden.
test("a terminal of the hidden bottom dock never has the focus, and choosing its row shows the dock", () => {
	fresh();
	const chat = ws.openTab(W, { kind: "chat", label: "omp" });
	const dock = ws.bottomGroup(W);
	docks.bottom = true;
	const term = ws.openTab(W, { kind: "terminal", label: "Terminal", pty: "dock-1" }, dock.id);
	// Hidden by the button of the title bar, which leaves the saved focus on it.
	docks.bottom = false;
	expect(ws.focusedTab(W)?.id).toBe(chat.id);
	showTab(term);
	expect(docks.bottom).toBe(true);
	expect(ws.focusedTab(W)?.id).toBe(term.id);
	delete ws.doc.bottomGroup[W];
	docks.bottom = false;
});

test("a terminal kept running leaves its tab and comes back as the same one, without being killed", () => {
	if (!ws.worktree(W)) ws.doc.worktrees.push({ id: W, repoId: W, path: "/tmp/w", name: "w", isMain: true });
	fresh();
	killed.length = 0;
	const term = ws.openTab(W, { kind: "terminal", label: "Terminal", pty: "keep-1" });
	expect(detach(term.id)).toBe(true);
	expect(ws.tab(term.id)).toBeUndefined();
	expect(ws.closedIn(W)).toEqual([]);
	expect(reattach(term.id)?.pty).toBe("keep-1");
	expect(ws.focusedTab(W)?.id).toBe(term.id);
	expect(ws.doc.detached).toEqual([]);
	expect(killed).toEqual([]);
	ws.closeTab(term.id);
});
