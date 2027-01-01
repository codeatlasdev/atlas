// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1569: what a person sees after a reboot. The host's answers are hostd's own (`testdata/hostd/pty_returned.json`,
// written by `crates/atlas-cli/tests/hostd/term_return.rs`): p1 registered how it continues, p2 had a command in
// front, p3 was a shell at rest.
import "../../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import said from "../../../../../../testdata/hostd/pty_returned.json";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

const calls = [];
let listed = said.lost;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "host_pty_list") return structuredClone(listed);
		if (cmd === "host_call") {
			// A chat of an earlier file still keeps its draft in this process.
			if (!args.cmd.startsWith("pty_")) return {};
			calls.push([args.cmd, args.args.pty, ...(args.args.dismiss ? ["dismiss"] : [])]);
			if (args.cmd === "pty_return") listed = listed.map((p) => (p.pty === args.args.pty ? back(p.pty) : p));
			// As hostd: resumed or dismissed, nothing is offered any more.
			if (args.cmd === "pty_resume")
				listed = listed.map((p) => (p.pty === args.args.pty ? { ...back(p.pty), returned: undefined } : p));
			return {};
		}
		calls.push([cmd, args]);
		return cmd === "agent_command" ? { argv: ["codex", "resume", "s1"], env: {}, label: "Codex" } : null;
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button", "Button/IconButton");
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { restartTab } = await import("#lib/stores/agentRestart.ts");
const { default: ReturnedLine } = await import("./ReturnedLine.svelte");

const back = (pty) => said.back.find((p) => p.pty === pty);
const tab = (id, pty, worktreeId = "w", extra = {}) => ({
	id,
	pty,
	worktreeId,
	kind: "terminal",
	label: id,
	...extra,
});
const saved = [ws.doc.tabs, ws.doc.worktrees, ws.restart];
const replaced = [];
ws.restart = async (id) => void replaced.push(id);
afterAll(() => {
	[ws.doc.tabs, ws.doc.worktrees, ws.restart] = saved;
	ws.ptys = {};
	ws.ptysKnown = false;
});
beforeEach(() => {
	calls.length = replaced.length = 0;
	listed = said.lost;
	ws.ptys = {};
	ws.exited = {};
	ws.doc.worktrees = [{ id: "w", repoId: "w", path: "/projects/loja-orbita", name: "w", isMain: true }];
});

test("open tabs come back by themselves, in their order, and nothing is run", async () => {
	// p3 has no tab: it is nobody's to start.
	ws.doc.tabs = [tab("second", "p2"), tab("first", "p1")];
	await ws.syncPtys();
	expect(calls.toSorted()).toEqual([
		["pty_return", "p1"],
		["pty_return", "p2"],
	]);
	expect(ws.doc.tabs.map((t) => [t.id, t.pty])).toEqual([
		["second", "p2"],
		["first", "p1"],
	]);
	expect(ws.ended(ws.doc.tabs[0])).toBeNull();
});

const shown = (worktreeId) => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ReturnedLine, { target, props: { worktreeId } }));
	return { target, done: () => (unmount(app), target.remove()) };
};

test("one line per worktree, the command in full, and one action that runs only what was registered", async () => {
	ws.doc.tabs = [tab("a", "p1"), tab("b", "p2"), tab("c", "p3", "other")];
	await ws.syncPtys();
	listed = [...said.back];
	await ws.syncPtys();
	calls.length = 0;
	const one = shown("w");
	const two = shown("other");
	const none = shown("empty");
	expect(one.target.querySelectorAll("section")).toHaveLength(1);
	expect(one.target.textContent).toContain("2 terminals came back");
	expect(one.target.textContent).toContain("1 conversation can go on");
	expect([...one.target.querySelectorAll("code")].map((c) => c.textContent)).toEqual([
		said.lost[0].returned.command.line,
	]);
	expect(one.target.textContent).toContain("automatic approval");
	expect(two.target.textContent).toContain("1 terminal came back");
	expect(two.target.querySelector("code")).toBeNull();
	expect(none.target.textContent.trim()).toBe("");
	expect(calls).toEqual([]);

	[...one.target.querySelectorAll("button")].find((b) => b.textContent.includes("Resume")).click();
	await until(() => calls.length === 2, "both terminals to be answered for");
	expect(calls).toEqual([
		["pty_resume", "p1"],
		["pty_resume", "p2", "dismiss"],
	]);
	for (const s of [one, two, none]) s.done();
});

test("Restart on a lost terminal continues it; the pty is not killed or replaced", async () => {
	listed = [said.lost[0]];
	ws.doc.tabs = [tab("a", "p1", "w", { argv: ["wizard"] })];
	// As the pane has it for a lost terminal: ended, so nothing is asked about what it would lose.
	ws.ptys = { p1: said.lost[0] };
	ws.ptysKnown = true;
	ws.exited = { p1: null };
	await restartTab("a");
	expect(calls).toEqual([["pty_resume", "p1"]]);
	expect(replaced).toEqual([]);
});

test("a conversation the app continues after a reboot is never given automatic approval", async () => {
	ws.doc.tabs = [tab("a", "p2", "w", { agent: "codex", session: "s1", argv: ["codex"] })];
	await ws.syncPtys();
	// Only the app knows how to continue it: it stays as it was until the person says so.
	expect(calls).toEqual([]);
	await restartTab("a");
	expect(calls.find((c) => c[0] === "agent_command")[1]).toMatchObject({ resume: "s1", ask: true });
});
