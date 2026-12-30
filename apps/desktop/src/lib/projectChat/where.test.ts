// @ts-nocheck bun test runtime types are not part of the app tsconfig
// An empty chat can work in a worktree of its own: created by the app's worktree command, with the message delivered
// there once, and typing never blocked while it is made.
import "../../../test/setup.ts";
import { toast } from "@codeatlasdev/ui";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const calls = [];
const events = {};
let fail = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push([cmd === "host_call" ? args.cmd : cmd, args?.args ?? args]);
		if (cmd === "worktree_create") {
			if (fail) throw new Error("a branch of that name exists");
			return { creation_id: "k1" };
		}
		if (cmd !== "host_call") return cmd === "projects_list" ? [] : null;
		if (args.cmd === "chat_open")
			return {
				conversation: args.args.conversation ?? "c-new",
				agent: "claude",
				cwd: "/w/new",
				capabilities: {},
				options: {},
				queue: { items: [], paused: false },
				asks: [],
			};
		if (args.cmd === "chat_send") return { state: "accepted", queued: false };
		return { events: [], seq: 0, gen: 0 };
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, f) => ((events[name] = f), () => {}),
	emit: async () => {},
}));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));

const { proposeName } = await import("#lib/branchName.ts");
const { moveToWorktree, keepWhere, whereOf } = await import("./where.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { saveDraft, loadDraft } = await import("#lib/chat/draft.ts");

const saved = { doc: { ...ws.doc }, refresh: store.refresh, projects: store.projects };
afterAll(() => {
	Object.assign(ws.doc, saved.doc);
	store.refresh = saved.refresh;
	store.projects = saved.projects;
	// The refused worktree said so in a toast, and the store of toasts is every later file's too.
	toast.items.forEach((t) => toast.remove(t.id));
});

let tab;
beforeEach(() => {
	calls.length = 0;
	fail = false;
	localStorage.clear();
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {} });
	ws.doc.worktrees = [{ id: "shop", repoId: "shop", name: "shop", path: "/w/shop", isMain: true }];
	ws.select("shop");
	// What the refresh after a creation finds.
	store.refresh = async () => {
		store.projects = [
			{ id: "shop", name: "shop", kind: "project", root: "/w/shop", parent: null },
			{ id: "new", name: "coupon", kind: "project", root: "/w/new", parent: "shop" },
		];
	};
	tab = ws.openTab("shop", { kind: "chat", label: "Claude", agent: "claude", conversation: "c-old" });
});

test("the branch name is proposed from the first words", () => {
	expect(proposeName("Adicionar o cupom no carrinho, por favor\nmais detalhes")).toBe(
		"adicionar-o-cupom-no-carrinho",
	);
	expect(proposeName("Correção do botão")).toBe("correcao-do-botao");
	expect(proposeName("  ?!  ")).toBe("");
});

test("the choice is remembered per project", () => {
	keepWhere("shop", "new");
	expect([whereOf("shop"), whereOf("payments")]).toEqual(["new", "here"]);
});

test("the chat moves into the new worktree with what was sent and what is being typed", async () => {
	const held = [{ text: "add the coupon field", images: [] }];
	const moved = moveToWorktree(tab, "claude", "coupon", held);
	await until(() => events["worktree://progress"], "the app listens for the creation");
	// Sent and typed while git works: nothing is blocked.
	held.push({ text: "and test it", images: [] });
	saveDraft("c-old", { text: "half a thought", images: [] });
	events["worktree://progress"]({
		payload: { creation_id: "k1", step: "done", worktree: { id: "new", name: "coupon", base: "main" } },
	});
	expect(await moved).toBe(true);
	expect(calls.find(([c]) => c === "worktree_create")[1]).toMatchObject({ repoId: "shop", name: "coupon" });
	expect(calls.filter(([c]) => c === "chat_send").map(([, a]) => [a.conversation, a.text])).toEqual([
		["c-new", "add the coupon field"],
		["c-new", "and test it"],
	]);
	expect(loadDraft("c-new").text).toBe("half a thought");
	const chats = (id) =>
		ws
			.tabsOf(id)
			.filter((t) => t.kind !== "services")
			.map((t) => t.kind);
	expect(chats("shop")).toEqual([]);
	// No empty terminal beside the chat that was asked for.
	expect(chats("new")).toEqual(["chat"]);
});

test("a worktree that cannot be created moves nothing", async () => {
	fail = true;
	expect(await moveToWorktree(tab, "claude", "coupon", [{ text: "x", images: [] }])).toBe(false);
	expect(ws.tabsOf("shop").map((t) => t.id)).toContain(tab.id);
	expect(calls.some(([c]) => c === "chat_send")).toBe(false);
});
