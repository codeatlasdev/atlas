// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { join } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { emptyDoc } from "#lib/stores/workspaceTypes.ts";

// The owner's pictures (alpha.36): with its folder closed, the sidebar showed "2" and nothing else, while the chat on
// screen was one of the two.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => new Promise(() => {}), Channel: class {} }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
await mockModule(
	join(import.meta.dir, "../stores/theme.svelte.ts"),
	() => ({ themes: { current: { appearance: "light" } } }),
	{ real: false },
);
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Spinner", "Button", "Tooltip", "DropdownMenu", "ContextMenu");

// Dynamic imports on purpose: these load after the module mocks and the Svelte loader above exist.
const { flushSync, mount, unmount } = await import("svelte");
const { default: FolderList } = await import("./FolderList.svelte");
const { chatItem, folders } = await import("./folders.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { openWork } = await import("#lib/stores/openAgents.ts");
const { chats } = await import("#lib/sessions/chats.svelte.ts");

const saved = [ws.doc, agents.status];
let app;
const target = document.body.appendChild(document.createElement("div"));
afterAll(() => {
	if (app) void unmount(app);
	target.remove();
	[ws.doc, agents.status] = saved;
});

test("a closed folder says the chat on screen is in it, and what happens inside", async () => {
	ws.doc = emptyDoc();
	agents.status = {};
	ws.doc.worktrees.push({ id: "w1", repoId: "w1", path: "/p/shop", name: "shop", isMain: true });
	ws.select("w1");
	const chat = (conversation) => ws.openTab("w1", { kind: "chat", label: "omp", agent: "omp", conversation });
	const asks = chat("c1");
	const shown = chat("c2");
	agents.status[asks.id] = { state: "waiting", state_started_at: 1 };
	folders.remember("/p/shop", [
		{ id: "f1", name: "web", collapsed: true, items: [chatItem("c1"), chatItem("c2")] },
		{ id: "f2", name: "api", collapsed: true, items: [chatItem("c3")] },
	]);
	app = mount(FolderList, {
		target,
		props: {
			root: "/p/shop",
			get rows() {
				return openWork();
			},
		},
	});
	flushSync();
	const row = (name) => target.querySelector(`[role="group"][aria-label="${name}"] .folder`);
	expect(ws.focusedTab("w1").id).toBe(shown.id);
	expect(row("web").hasAttribute("data-holds")).toBe(true);
	expect(row("web").querySelector("button").textContent).toContain("has the one on screen");
	expect(row("web").querySelector('[data-mark="waiting"]')).not.toBeNull();
	expect(row("api").hasAttribute("data-holds")).toBe(false);
	expect(row("api").querySelector("[data-mark]")).toBeNull();
});

// The owner's report (alpha.36): closing an omp tab that was filed took it out of its folder.
test("a chat a person filed keeps its row when its tab closes, and one press opens the same session", () => {
	if (app) void unmount(app);
	target.replaceChildren();
	ws.doc = emptyDoc();
	agents.status = {};
	ws.doc.worktrees.push({ id: "w1", repoId: "w1", path: "/p/shop", name: "shop", isMain: true });
	ws.select("w1");
	const tab = ws.openTab("w1", { kind: "chat", label: "omp", agent: "omp", conversation: "c9" });
	chats.list = [{ conversation: "c9", agent: "omp", cwd: "/p/shop", title: "fix the checkout" }];
	folders.remember("/p/shop", [{ id: "f1", name: "web", collapsed: false, items: [chatItem("c9")] }]);
	app = mount(FolderList, {
		target,
		props: {
			root: "/p/shop",
			get rows() {
				return openWork();
			},
		},
	});
	ws.closeTab(tab.id);
	flushSync();
	const row = [...target.querySelectorAll("button")].find((b) => b.textContent.includes("fix the checkout"));
	expect(row?.textContent).toContain("closed");
	row.click();
	flushSync();
	expect(ws.focusedTab("w1")?.conversation).toBe("c9");
});
