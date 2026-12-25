// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Audit of 2026-12-23: only ⌘W asked before killing a program; a tab's ✕, middle click and the bulk closes did not,
// ⌘W on a loose file closed a hidden tab, and edits that could not be saved were dropped. Real tab group and dialogs.
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const invoked: string[] = [];
const args: Record<string, unknown> = {};
const events: Record<string, (e: { payload: unknown }) => void> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => (invoked.push(cmd), (args[cmd] = a), cmd === "swipe_native" ? false : null),
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, f) => ((events[name] = f), () => {}),
	emit: async () => {},
}));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "Dialog", "DropdownMenu", "DropdownMenu/DropdownMenuItem", "Tooltip");
await mockModule("#lib/components/panes/TerminalPane.svelte", async () => ({
	default: (await import("../../../test/StandIn.svelte")).default,
}));
const { host } = await import("#lib/host.ts");
/** pty id → foreground program name; the shell of every tab is zsh. */
let fg: Record<string, string> = {};
let disk = "one\n";
let mtime = 1;
const fake = {
	ptyInfo: async (id) => ({ argv: ["/bin/zsh"], fg: fg[id] ? { name: fg[id] } : null }),
	ptyKill: async () => {},
	fsStat: async () => ({ kind: "file", size: disk.length, mtime }),
	fsRead: async () => ({ data: btoa(disk), truncated: false }),
	fsWrite: async (_p, t) => ((disk = t), mtime++),
	fsWatch: async () => {},
	fsUnwatch: async () => {},
};
const real = {};
beforeAll(() => {
	for (const k of Object.keys(fake)) real[k] = host[k];
	Object.assign(host, fake);
});
afterAll(() => Object.assign(host, real));

const { flushSync, mount, unmount } = await import("svelte");
const { m } = await import("#lib/i18n/m.ts");
const { ws, leaves } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { loose } = await import("#lib/stores/loose.svelte.ts");
const { closeActive, closeAll } = await import("./closeTab.ts");
const { default: PaneTreeHarness } = await import("../../../test/PaneTreeHarness.svelte");
const { startQuitGuard } = await import("#lib/editor/quitGuard.svelte.ts");
// An earlier file in the process may have started it on its own mocks: start it again on these.
startQuitGuard()();
const stopQuitGuard = startQuitGuard();
afterAll(stopQuitGuard);

/** What this file changes in the workspace goes back for the next file in the process. */
const savedDoc = { ...ws.doc };
const savedView = ws.view;
afterAll(async () => {
	Object.assign(ws.doc, savedDoc);
	ws.view = savedView;
	agents.status = {};
	ask.current = null;
	target.remove();
	// The tab group registered swipe zones: the engine goes back to never having been asked.
	(await import("#lib/shell/nativeSwipe.ts")).stopNativeSwipe();
});

const { EditorView } = await import("@codemirror/view");
const realFocus = EditorView.prototype.focus;
beforeAll(() => (EditorView.prototype.focus = () => {}));
afterAll(() => (EditorView.prototype.focus = realFocus));
let app;
const target = document.createElement("div");
document.body.append(target);
const group = () => ws.group(leaves(ws.doc.layouts.w)[0]);
const ids = () => [...group().order];
const terminal = (pty, name, extra = {}) => {
	if (name) fg[pty] = name;
	return ws.openTab("w", { kind: "terminal", label: pty, pty, ...extra }, group().id);
};
const x = (t) => target.querySelector(`[data-tab-id="${t.id}"] button.x`).click();
const settle = async () => {
	for (let i = 0; i < 30; i++) {
		flushSync();
		await new Promise((r) => setTimeout(r, 0));
	}
};

beforeEach(() => {
	fg = {};
	disk = "one\n";
	invoked.length = 0;
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {}, bottomGroup: {}, closed: {} });
	ws.doc.worktrees = [{ id: "w", repoId: "r", path: "/tmp/w", name: "w", isMain: true }];
	ws.select("w");
	ws.view = "worktree";
	app = mount(PaneTreeHarness, { target, props: { id: "w" } });
	flushSync();
});
afterEach(async () => {
	ask.current?.resolve(false);
	ask.current = null;
	await unmount(app);
	agents.status = {};
	for (const f of [...loose.files]) loose.close(f);
	document.body.querySelectorAll("[role=dialog]").forEach((d) => d.remove());
});

test("the tab's ✕ and a middle click ask before ending a running program", async () => {
	const t = terminal("p1", "vim");
	await settle();
	x(t);
	await until(() => ask.current, "the question");
	expect(ask.current.title).toContain("vim");
	expect(ids()).toContain(t.id);
	ask.current.resolve(false);
	ask.current = null;
	target
		.querySelector(`[data-tab-id="${t.id}"]`)
		.dispatchEvent(new MouseEvent("auxclick", { button: 1, bubbles: true }));
	await until(() => ask.current, "the question again");
	ask.current.resolve(true);
	await until(() => !ids().includes(t.id), "the tab closed");
});

test("an idle shell and an agent that is done close without a question", async () => {
	const shell = terminal("p1", "zsh");
	const done = terminal("p2", "omp", { agent: "omp", argv: ["omp"] });
	agents.status[done.id] = { state: "done", agent: "omp" };
	await settle();
	x(shell);
	x(done);
	await until(() => !ids().includes(shell.id) && !ids().includes(done.id), "both closed");
	expect(ask.current).toBeNull();
});

test("a working agent counts even when its process is the tab's own command", async () => {
	const t = terminal("p1", "omp", { agent: "omp", argv: ["omp"] });
	agents.status[t.id] = { state: "working", agent: "omp" };
	await settle();
	ws.activate(t.id);
	void closeActive();
	await until(() => ask.current, "the question");
	expect(ask.current.title).toContain("omp");
});

test("close all asks once, naming everything that runs", async () => {
	terminal("p1", "vim");
	terminal("p2", "cargo");
	terminal("p3", "zsh");
	await settle();
	void closeAll();
	await until(() => ask.current, "the question");
	expect(ask.current.title).toContain("vim");
	expect(ask.current.title).toContain("cargo");
	ask.current.resolve(true);
	ask.current = null;
	await until(() => ids().every((id) => ws.tab(id).kind === "services"), "all but the pinned Panel closed");
	expect(ask.current).toBeNull();
});

test("⌘W with a loose file on screen closes that file, not a hidden tab; in Agents it does nothing", async () => {
	const t = terminal("p1", "zsh");
	loose.open("/tmp/notes.txt");
	await closeActive();
	await settle();
	expect(loose.files).toEqual([]);
	expect(ids()).toContain(t.id);
	ws.view = "agents";
	await closeActive();
	await settle();
	expect(ids()).toContain(t.id);
});

const answer = async (label) => {
	const button = () =>
		[...document.querySelectorAll("[role=dialog] button")].find((b) => b.textContent.trim() === label);
	await until(button, `the ${label} button`);
	button().click();
};

test("a file in conflict asks Keep, Discard or Cancel on close and on quit", async () => {
	const t = ws.openTab("w", { kind: "editor", label: "a.txt", path: "a.txt" }, group().id);
	await until(() => target.querySelector(".cm-content"), "the editor");
	const view = EditorView.findFromDOM(target.querySelector(".cm-editor"));
	view.dispatch({ changes: { from: 0, insert: "mine " } });
	disk = "theirs, and longer\n";
	mtime++;
	x(t);
	await answer("Cancel");
	await settle();
	expect(ids()).toContain(t.id);
	expect(disk).toBe("theirs, and longer\n");

	// The shell held a quit: nothing quits until the question is answered.
	// The tab says why.
	expect(target.querySelector(`[data-tab-id="${t.id}"] [role=img]`)?.getAttribute("aria-label")).toContain(
		"changed on disk",
	);

	events["app://quit-requested"]({ payload: "quit" });
	await answer("Cancel");
	await settle();
	expect(invoked).not.toContain("app_quit");

	events["app://quit-requested"]({ payload: "quit" });
	await answer("Keep my version");
	await until(() => invoked.includes("app_quit"), "the quit");
	expect(disk).toBe("mine one\n");
});

// The shell lets a second quit through when the first was never acknowledged, so the acknowledgement comes first.
test("a held relaunch is acknowledged before the question, and Keep relaunches with the answer", async () => {
	ws.openTab("w", { kind: "editor", label: "b.txt", path: "b.txt" }, group().id);
	await until(() => target.querySelector(".cm-content"), "the editor");
	const view = EditorView.findFromDOM(target.querySelector(".cm-editor"));
	view.dispatch({ changes: { from: 0, insert: "mine " } });
	disk = "theirs, and longer\n";
	mtime++;

	events["app://quit-requested"]({ payload: "relaunch" });
	expect(invoked).toContain("app_quit_seen");
	expect(invoked).not.toContain("relaunch");
	await answer("Keep my version");
	await until(() => invoked.includes("relaunch"), "the relaunch");
	expect(args.relaunch).toEqual({ answered: true });
	expect(disk).toBe("mine one\n");
});

test("a terminal the host will not describe is asked about, never killed in silence", async () => {
	const t = terminal("mute", "vim");
	await settle();
	const described = host.ptyInfo;
	host.ptyInfo = async () => {
		throw new Error("host busy");
	};
	try {
		x(t);
		await until(() => ask.current, "a question");
		expect(ids()).toContain(t.id);
		// Nothing was read, so nothing is claimed to be running.
		expect(ask.current.title).toBe(m.shell_commands_cannot_tell({ name: "mute" }));
		ask.current.resolve(false);
	} finally {
		host.ptyInfo = described;
	}
});

// After a reboot or a hostd restart every restored tab names a pty the host no longer has.
test("a tab whose terminal is gone closes with no question", async () => {
	const t = terminal("lost", "");
	await settle();
	const { ptys, ptysKnown } = ws;
	const described = host.ptyInfo;
	ws.ptys = {};
	ws.ptysKnown = true;
	host.ptyInfo = async () => {
		throw new Error("unknown pty lost");
	};
	try {
		x(t);
		await until(() => !ids().includes(t.id), "the tab closed");
		expect(ask.current).toBeNull();
	} finally {
		host.ptyInfo = described;
		Object.assign(ws, { ptys, ptysKnown });
	}
});

test("a live terminal the host refuses to describe is asked about", async () => {
	const t = terminal("live", "vim");
	await settle();
	const { ptys, ptysKnown } = ws;
	const described = host.ptyInfo;
	ws.ptys = { live: {} };
	ws.ptysKnown = true;
	host.ptyInfo = async () => {
		throw new Error("not allowed");
	};
	try {
		x(t);
		await until(() => ask.current, "a question");
		expect(ids()).toContain(t.id);
		ask.current.resolve(false);
	} finally {
		host.ptyInfo = described;
		Object.assign(ws, { ptys, ptysKnown });
	}
});
