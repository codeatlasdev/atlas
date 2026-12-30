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
const heard: ((e: { payload: unknown }) => void)[] = [];
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, f) => (name === "host://event" && heard.push(f), () => {}),
}));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button");
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { default: TerminalPane } = await import("./TerminalPane.svelte");
const { m } = await import("#lib/i18n/m.ts");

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

// #1573: a program that stops reading took the keys with no sign of it.
test("a terminal whose program does not read what is typed says so, until it reads again", () => {
	ws.ptysKnown = false;
	const t = { id: "t2", kind: "terminal", worktreeId: "w", groupId: "g", pty: "p-slow" };
	const box = document.createElement("div");
	document.body.append(box);
	const pane = flushSync(() =>
		mount(TerminalPane, { target: box, props: { t, pty: t.pty, active: true, focused: false } }),
	);
	const say = (pty, waiting, host) => {
		for (const f of heard) f({ payload: { ev: "pty_input", pty, waiting, host } });
		flushSync();
	};
	say("another", true);
	expect(box.textContent.trim()).toBe("");
	say("p-slow", true);
	expect(box.textContent).toContain(m.workbench_term_pane_input_waiting());
	say("p-slow", false);
	expect(box.textContent.trim()).toBe("");
	// The program may well be reading: it is the terminal host that stands still.
	say("p-slow", true, true);
	expect(box.textContent).toContain(m.workbench_term_pane_input_host());
	say("p-slow", false, true);
	expect(box.textContent.trim()).toBe("");
	unmount(pane);
	box.remove();
});

// #1573: input waiting when hostd died is gone, and nothing said so.
test("a terminal whose waiting input a restart lost says so, until something is typed", () => {
	ws.ptysKnown = false;
	ws.ptys["p-lost"] = { pty: "p-lost", input_lost: true };
	const t = { id: "t3", kind: "terminal", worktreeId: "w", groupId: "g", pty: "p-lost" };
	const box = document.createElement("div");
	document.body.append(box);
	const pane = flushSync(() =>
		mount(TerminalPane, { target: box, props: { t, pty: t.pty, active: true, focused: false } }),
	);
	expect(box.textContent).toContain(m.workbench_term_pane_input_lost());
	for (const f of heard) f({ payload: { ev: "pty_input", pty: "p-lost", lost: false } });
	flushSync();
	expect(box.textContent.trim()).toBe("");
	unmount(pane);
	box.remove();
	delete ws.ptys["p-lost"];
});

// 2026-12-30: macOS opened a new login by itself; an agent left in the old one could not sign a commit, in silence.
test("a terminal of a login that ended says so and opens again on a press; a task's own does not", async () => {
	ws.ptysKnown = false;
	ws.ptys["p-over"] = { pty: "p-over", login_over: true };
	const box = document.createElement("div");
	document.body.append(box);
	const open = (watch) => {
		const t = { id: "t4", kind: "terminal", worktreeId: "w", groupId: "g", pty: "p-over", watch };
		return flushSync(() =>
			mount(TerminalPane, { target: box, props: { t, pty: t.pty, active: true, focused: false } }),
		);
	};
	let pane = open();
	expect(box.textContent).toContain(m.workbench_term_pane_login_over());
	const again = [];
	const real = ws.restart;
	ws.restart = async (tab) => void again.push(tab);
	try {
		[...box.querySelectorAll("button")]
			.find((b) => b.textContent.includes(m.workbench_term_pane_reopen()))
			.click();
		await new Promise((r) => setTimeout(r, 0));
	} finally {
		ws.restart = real;
	}
	expect(again).toEqual(["t4"]);
	unmount(pane);
	pane = open({ host: "local" });
	expect(box.textContent.trim()).toBe("");
	unmount(pane);
	box.remove();
	delete ws.ptys["p-over"];
});
