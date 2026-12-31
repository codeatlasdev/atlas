// @ts-nocheck bun test runtime types are not part of the app tsconfig
// ⌘K goes to any chat or agent of any project in one Enter; before, it listed only terminal tabs.
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

let hostChats = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) =>
		cmd === "host_call" && args.cmd === "chat_sessions" ? { sessions: hostChats, more: false } : null,
	Channel: class {},
}));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
await (await import("../../../test/uiKit.ts")).useRealKit("Kbd");

const { flushSync, mount, unmount } = await import("svelte");
const { default: Palette } = await import("#lib/components/Palette.svelte");
const go = await import("./goItems.svelte.ts");
const { crewWaiting } = await import("#lib/stores/crewWaiting.svelte.ts");
const { jumpItems } = go;
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");

const saved = { doc: { ...ws.doc }, projects: store.projects, selected: store.selected };
afterAll(() => {
	Object.assign(ws.doc, saved.doc);
	store.projects = saved.projects;
	store.selected = saved.selected;
});

let view;
beforeEach(() => {
	hostChats = [];
	store.projects = ["shop", "payments"].map((n) => ({
		id: n,
		name: n,
		kind: "project",
		root: `/w/${n}`,
		parent: null,
	}));
	Object.assign(ws.doc, {
		tabs: [],
		groups: [],
		layouts: {},
		focusedGroup: {},
		recentTabs: {},
		recentWorktrees: [],
	});
	ws.doc.worktrees = [
		{ id: "shop", repoId: "shop", name: "shop", path: "/w/shop", branch: "main", isMain: true },
		{
			id: "payments",
			repoId: "payments",
			name: "payments",
			path: "/w/payments",
			branch: "feat/refunds",
			isMain: true,
		},
	];
	ws.select("shop");
});
afterEach(async () => {
	if (view) await unmount(view);
	view = undefined;
	agents.status = {};
	localStorage.clear();
	document.body.innerHTML = "";
});

const chat = (worktreeId, label, agent, state) => {
	const tab = ws.openTab(worktreeId, { kind: "chat", label, agent, conversation: `c-${label}` });
	if (state) agents.status[tab.id] = { state, agent };
	return tab;
};

/** Open ⌘K, type, press Enter. */
function jumpTo(words) {
	view = mount(Palette, { target: document.body, props: { open: true, items: jumpItems } });
	flushSync();
	const input = document.querySelector("input");
	input.value = words;
	input.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	const rows = [...document.querySelectorAll(".row .label")].map((r) =>
		r.textContent.replace(/\s+/g, " ").trim(),
	);
	input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
	return rows;
}

for (const [by, words] of [
	["title", "refund webhook"],
	["project", "payments refund"],
	["branch", "feat/refunds"],
	["engine", "codex"],
])
	test(`a chat of another project is found by its ${by} and Enter goes there`, () => {
		chat("shop", "Coupon field", "claude");
		const there = chat("payments", "Refund webhook", "codex");
		ws.select("shop");
		store.selected = "shop";
		jumpTo(words);
		expect(ws.selected.id).toBe("payments");
		expect(ws.focusedTab("payments").id).toBe(there.id);
	});

test("what waits for the person is first, then what is working, also when another match scores better", () => {
	chat("shop", "fix", "claude");
	chat("shop", "fix the header while working", "claude", "working");
	chat("payments", "the slow one to fix, waiting", "claude", "waiting");
	const rows = jumpTo("fix");
	expect(rows.slice(0, 3)).toEqual(["the slow one to fix, waiting", "fix the header while working", "fix"]);
});

// Also one that began in a terminal: it is no chat yet, and Enter goes on with it in one.
test("a session no tab shows is found by what was asked, whatever engine ran it", async () => {
	hostChats = [
		{
			agent: "codex",
			session_id: "s1",
			cwd: "/w/payments",
			updated_ms: 1,
			title: "Migrate the invoices table",
		},
	];
	await go.refresh();
	expect(go.goItems().map((i) => i.label)).toEqual(["Migrate the invoices table"]);
	// Open in a terminal that has a tab, it is that tab.
	const tab = ws.openTab("payments", { kind: "terminal", label: "codex" });
	hostChats = [{ ...hostChats[0], open: { in: "terminal", pane: tab.id, state: "working" } }];
	await go.refresh();
	expect(go.goItems()).toHaveLength(1);
});

test("a chat whose tab was closed is still found, by what was asked", async () => {
	hostChats = [
		{
			conversation: "old",
			agent: "claude",
			cwd: "/w/payments",
			session_id: "s-old",
			updated_ms: 1,
			title: "Migrate the invoices table",
		},
	];
	await go.refresh();
	await until(() => go.goItems().length, "hostd's list");
	jumpTo("invoices");
	await until(() => ws.focusedTab("payments")?.conversation === "old", "its chat");
});

// One palette: the crew is in the same list, and one that needs the person stands with what waits.
test("crewmates are listed with the chats, the one that needs you first", () => {
	const mate = (id, name, rank) => ({ hostKey: "", id, name, role: "Reviews pull requests", rank });
	crewWaiting.mates = [mate("z", "Zoro", 2), mate("n", "Nami", 0)];
	chat("shop", "Coupon field", "claude", "working");
	try {
		const rows = jumpTo("");
		expect(rows.slice(0, 2)).toEqual(["Nami", "Coupon field"]);
		expect(rows).toContain("Zoro");
	} finally {
		crewWaiting.mates = [];
	}
});

test("what waits is listed oldest first", () => {
	const mate = (id, name, since) => ({ hostKey: "", id, name, role: "", rank: 0, since });
	crewWaiting.mates = [mate("n", "Nami", 2000), mate("z", "Zoro", 1000)];
	const names = jumpItems()
		.filter((i) => i.face)
		.map((i) => i.label);
	crewWaiting.mates = [];
	expect(names).toEqual(["Zoro", "Nami"]);
});

// Every worktree was listed, twice for the ones used last, before the first command: they are not places to go to.
test("with nothing typed each project is one line and no worktree is listed; its name or branch still finds one", () => {
	store.projects = [
		...store.projects,
		{ id: "wt", name: "cart", kind: "project", root: "/wt/cart", parent: "shop", branch: "fix/cart-total" },
	];
	ws.doc.worktrees.push({
		id: "wt",
		repoId: "shop",
		name: "cart",
		path: "/wt/cart",
		branch: "fix/cart-total",
	});
	const names = (items) => items.map((i) => i.label);
	expect(
		names(jumpItems())
			.filter((n) => ["shop", "payments", "cart", "main"].includes(n))
			.sort(),
	).toEqual(["payments", "shop"]);
	jumpTo("cart-total");
	expect(ws.selected.id).toBe("wt");
});
