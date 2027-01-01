// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// The one button that removes worktrees must never offer one with something in it.
const risk = { clean: null, talking: null, live: null, pinned: null, dirty: "dirty", ahead: "unpushed" };
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "worktree_risk") {
			if (args.id === "broken") throw "git is not answering";
			return { kept: risk[args.id] };
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.useRealKit(
	"Button",
	"Checkbox",
	"Skeleton",
	"Spinner",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
);
const { flushSync, mount, unmount } = await import("svelte");
const { default: ProjectWorktrees } = await import("./ProjectWorktrees.svelte");
const { sidebar } = await import("#lib/components/sidebar/state.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const saved = [ws.doc.worktrees, ws.doc.tabs, store.projects, store.selected, ws.view];
let done;
afterEach(() => {
	done?.();
	sidebar.deleteIds = [];
});
afterAll(() => {
	[ws.doc.worktrees, ws.doc.tabs, store.projects, store.selected, ws.view] = saved;
});

test("removing the empty ones names only those git says hold nothing and nobody uses", async () => {
	const ids = [...Object.keys(risk), "broken"];
	const shop = { id: "shop", name: "shop", root: "/p/shop", parent: null };
	store.projects = [
		shop,
		...ids.map((id) => ({
			id,
			name: id,
			root: `/w/${id}`,
			branch: `feat/${id}`,
			parent: "shop",
			running: id === "live",
			pinned: id === "pinned",
		})),
	];
	ws.doc.worktrees = ids.map((id) => ({ id, repoId: "shop", path: `/w/${id}`, name: id, lastActivityAt: 1 }));
	ws.doc.tabs = [
		{ id: "t", worktreeId: "talking", kind: "terminal", label: "Terminal", pty: "p", createdAt: 1 },
	];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ProjectWorktrees, { target, props: { project: shop } }));
	done = () => (unmount(app), target.remove());
	const remove = () =>
		[...target.querySelectorAll("button")].find((b) => b.textContent.includes("Remove the ones"));
	await until(() => (flushSync(), !!remove()), "the list read");
	remove().click();
	expect(sidebar.deleteIds).toEqual(["clean"]);
});

test("the latest worktrees show and the rest wait behind their number", async () => {
	const ids = Array.from({ length: 9 }, (_, i) => `w${i}`);
	const shop = { id: "shop", name: "shop", root: "/p/shop", parent: null };
	store.projects = [
		shop,
		...ids.map((id) => ({
			id,
			name: id,
			root: `/w/${id}`,
			branch: `feat/${id}`,
			parent: "shop",
			running: true,
		})),
	];
	ws.doc.worktrees = ids.map((id, i) => ({
		id,
		repoId: "shop",
		path: `/w/${id}`,
		name: id,
		lastActivityAt: i,
	}));
	ws.doc.tabs = [];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ProjectWorktrees, { target, props: { project: shop } }));
	done = () => (unmount(app), target.remove());
	const more = () => [...target.querySelectorAll("button.fold")].at(0);
	await until(() => (flushSync(), !!more()), "the list read");
	expect(target.querySelectorAll("li")).toHaveLength(6);
	expect(target.textContent).toContain("feat/w8");
	expect(target.textContent).not.toContain("feat/w2");
	expect(more().textContent.trim()).toBe("Show 3 more");
	more().click();
	flushSync();
	expect(target.querySelectorAll("li")).toHaveLength(9);
});
