// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: an agent tab always says which project, worktree and branch the agent works in, and follows it.
import "../../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button");
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { default: AgentWhere } = await import("./AgentWhere.svelte");

const wt = (id, name, branch, isMain = false) => ({
	id,
	repoId: "shop",
	path: `/code/${id}`,
	name,
	branch,
	isMain,
});
const saved = [ws.doc.worktrees, ws.doc.tabs, store.projects, store.selected, ws.moveTabToWorktree];
ws.doc.worktrees = [wt("shop", "shop", "main", true), wt("fix", "shop-fix", "fix/login")];
store.projects = [{ id: "shop", name: "shop" }];
const tab = { id: "t1", worktreeId: "shop", agent: "omp" };
const target = document.createElement("div");
document.body.append(target);
const app = flushSync(() => mount(AgentWhere, { target, props: { tab } }));
afterAll(() => {
	unmount(app);
	target.remove();
	[ws.doc.worktrees, ws.doc.tabs, store.projects, store.selected, ws.moveTabToWorktree] = saved;
	delete agents.status.t1;
});

const text = () => target.textContent.replace(/\s+/g, " ").trim();
const at = (work_dir, work_branch) => {
	agents.status.t1 = { state: "working", agent: "omp", work_dir, work_branch };
	flushSync();
};

test("an agent in its tab's worktree shows project, worktree and branch, with nothing to do", () => {
	at("/code/shop", "main");
	expect(text()).toBe("shop › main checkout main");
	expect(target.querySelector("button")).toBeNull();
});

test("an agent that went to another worktree is shown there, with where it came from and a way to follow", () => {
	at("/code/fix", "fix/login");
	expect(text()).toBe("shop › shop-fix fix/login Moved here from main checkout Move tab there");
});

test("a branch switch where it works shows without the sidebar catching up", () => {
	at("/code/fix", "feat/new");
	expect(text()).toContain("shop-fix feat/new");
});

test("a checkout Atlas does not list is named by its folder", () => {
	at("/code/elsewhere", "x");
	expect(text()).toBe("Working outside the sidebar, in /code/elsewhere");
});

// The sidebar highlights `store.selected`: moving only the workspace left `main` lit under another worktree's tab.
test("following the agent moves the tab and the sidebar selection with it", () => {
	const moved = [];
	ws.moveTabToWorktree = (...a) => void moved.push(a);
	store.selected = "shop";
	at("/code/fix", "fix/login");
	target.querySelector("button").dispatchEvent(new MouseEvent("click", { bubbles: true }));
	expect(moved).toEqual([["t1", "fix"]]);
	expect(store.selected).toBe("fix");
});
