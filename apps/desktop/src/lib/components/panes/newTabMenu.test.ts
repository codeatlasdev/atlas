// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The + menu had one "new session" and one "new chat" for every installed agent, then the last chats, then what is done to
// a tab: some twenty lines to open one thing. A new one is of the default agent, and the chat itself changes agent.
import "../../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) =>
		cmd === "host_call" && args.cmd === "chat_sessions" ? { sessions: [] } : null,
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuSub",
	"DropdownMenu/DropdownMenuSubTrigger",
	"Spinner",
);
const { flushSync, mount, tick, unmount } = await import("svelte");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { default: NewTabMenu } = await import("./NewTabMenu.svelte");

const saved = [ws.doc.worktrees, ws.doc.groups, agents.list, agents.defaultAgent, agents.launch];
let app;
const target = document.createElement("div");
document.body.append(target);
afterAll(() => {
	if (app) unmount(app);
	target.remove();
	[ws.doc.worktrees, ws.doc.groups, agents.list, agents.defaultAgent, agents.launch] = saved;
});

const installed = (id, label, chat = true) => ({ id, label, installed: true, custom: false, chat });
const items = () =>
	[...document.querySelectorAll("[role=menuitem]")].map((i) => i.textContent.replace(/\s+/g, " ").trim());

test("with three agents installed, the menu has one chat and one agent terminal, both of the default agent", async () => {
	ws.doc.worktrees = [{ id: "w", repoId: "w", path: "/w", name: "w", isMain: true, branch: "main" }];
	ws.doc.groups = [{ id: "g", worktreeId: "w", order: [], activeTab: null }];
	agents.list = [installed("claude", "Claude Code"), installed("codex", "Codex"), installed("omp", "omp")];
	agents.defaultAgent = "codex";
	const launched = [];
	agents.launch = async (worktree, agent, opts) => void launched.push([worktree, agent, opts.chat]);
	app = flushSync(() => mount(NewTabMenu, { target, props: { groupId: "g", worktreeId: "w" } }));
	const press = async (name) => {
		target.querySelector("[aria-haspopup=menu]").click();
		flushSync();
		await until(() => items().some((i) => i.startsWith("New chat")), "the menu is open");
		const all = items();
		[...document.querySelectorAll("[role=menuitem]")].find((i) => i.textContent.includes(name)).click();
		flushSync();
		await tick();
		return all;
	};
	const asked = ws.asked;
	const all = await press("New chat");
	// The screen that asks: an agent starts with the first message.
	expect([ws.asked, launched]).toEqual([asked + 1, []]);
	expect(all.filter((i) => /chat/i.test(i))).toHaveLength(1);
	expect(all.filter((i) => /Claude|Codex|omp/.test(i))).toEqual(["Codex in the terminal"]);
	await press("Codex in the terminal");
	expect(launched).toEqual([["w", "codex", false]]);
});

test("a default agent that is not installed gives its place to the first one that is", () => {
	agents.list = [
		{ ...installed("omp", "omp"), installed: false },
		installed("aider", "Aider", false),
		installed("claude", "Claude Code"),
	];
	agents.defaultAgent = "omp";
	expect(agents.first()?.id).toBe("aider");
	expect(agents.first(true)?.id).toBe("claude");
	agents.list = [];
	expect(agents.first()).toBeUndefined();
});
