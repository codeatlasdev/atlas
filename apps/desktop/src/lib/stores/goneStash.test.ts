// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { GONE_KEPT, stash, unstash } from "./goneStash.ts";
import { emptyDoc, type Doc, type Worktree } from "./workspaceTypes.ts";

function doc(): Doc {
	const d = emptyDoc();
	d.worktrees = [{ id: "w", name: "feat" } as Worktree, { id: "other", name: "o" } as Worktree];
	d.tabs = [
		{ id: "t1", worktreeId: "w", groupId: "g1", kind: "terminal", title: "Terminal", createdAt: 1 },
		{ id: "t2", worktreeId: "other", groupId: "g2", kind: "terminal", title: "Terminal", createdAt: 1 },
	];
	d.groups = [{ id: "g1", worktreeId: "w", activeTab: "t1" }];
	d.layouts = { w: { type: "leaf", groupId: "g1" } };
	d.urlHistory = { w: ["http://a.test"] };
	return d;
}

function drop(d: Doc, id: string) {
	d.worktrees = d.worktrees.filter((w) => w.id !== id);
	d.tabs = d.tabs.filter((t) => t.worktreeId !== id);
	d.groups = d.groups.filter((g) => g.worktreeId !== id);
	delete d.layouts[id];
	delete d.urlHistory[id];
}

test("an undone removal gets its tabs, layout and history back", () => {
	const d = doc();
	const before = JSON.parse(JSON.stringify(d)) as Doc;
	stash(d, "w");
	drop(d, "w");
	unstash(d, "w");
	const byId = (a: { id: string }, b: { id: string }) => a.id.localeCompare(b.id);
	expect([...d.tabs].sort(byId)).toEqual([...before.tabs].sort(byId));
	expect(d.groups).toEqual(before.groups);
	expect(d.layouts).toEqual(before.layouts);
	expect(d.urlHistory).toEqual(before.urlHistory);
	expect(d.gone).toEqual({});
});

test("a worktree with nothing to lose is not stashed, and the stash is bounded", () => {
	const d = doc();
	d.worktrees.push({ id: "empty", name: "e" } as Worktree);
	stash(d, "empty");
	expect(d.gone).toEqual({});
	for (let i = 0; i <= GONE_KEPT; i++) {
		d.worktrees.push({ id: `x${i}`, comment: "keep" } as Worktree);
		stash(d, `x${i}`, i);
	}
	expect(Object.keys(d.gone)).toHaveLength(GONE_KEPT);
	expect(d.gone.x0).toBeUndefined();
});
