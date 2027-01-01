// @ts-nocheck bun test runtime types are not part of the app tsconfig
// "New chat" leads the sidebar and has keys. With no agent that can chat installed, and in a plain folder, the screen that
// asks has no message box, so the button did nothing and said nothing (found by CI's menu sweep, 2027-01-01).
import "../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null, Channel: class {} }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const saved = [ws.doc.worktrees, agents.list, agents.launch, updates.show];
afterAll(() => ([ws.doc.worktrees, agents.list, agents.launch, updates.show] = saved));

const omp = { id: "omp", label: "omp", installed: true, custom: false, chat: true };
const copy = { id: "w", repoId: "w", path: "/w", name: "w", isMain: true, branch: "main" };
let launched, shown, asked;
beforeEach(() => {
	[launched, shown, asked] = [[], [], ws.asked];
	agents.launch = async (...args) => void launched.push(args);
	updates.show = (at) => void shown.push(at);
	ws.doc.worktrees = [copy];
	agents.list = [omp];
});

test("in a project, the screen that asks", async () => {
	await agents.newChat("w");
	expect([ws.asked, launched, shown]).toEqual([asked + 1, [], []]);
});

test("with no agent that can chat, where one is installed", async () => {
	agents.list = [
		{ ...omp, installed: false },
		{ ...omp, id: "aider", chat: false },
	];
	await agents.newChat("w");
	expect([ws.asked, launched, shown]).toEqual([asked, [], ["agents"]]);
});

test("in a plain folder, whose first screen is its files, the chat itself", async () => {
	ws.doc.worktrees = [{ ...copy, plain: true }];
	await agents.newChat("w");
	expect([ws.asked, launched, shown]).toEqual([asked, [["w", "omp", { chat: true }]], []]);
});
