// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: the activity feed filed an agent's work under its tab's worktree, not the one it did it in.
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");

const saved = [ws.doc.tabs, ws.doc.worktrees, ws.doc.feed, ws.pushFeed];
const feed = [];
ws.pushFeed = (e) => void feed.push(e);
afterAll(() => {
	[ws.doc.tabs, ws.doc.worktrees, ws.doc.feed, ws.pushFeed] = saved;
	delete agents.status.f1;
});

test("activity is filed under the worktree the agent works in", () => {
	ws.doc.worktrees = [
		{ id: "shop", repoId: "shop", path: "/code/shop", name: "shop", isMain: true },
		{ id: "fix", repoId: "shop", path: "/code/fix", name: "fix", isMain: false },
	];
	ws.doc.tabs = [{ id: "f1", worktreeId: "shop", kind: "terminal", agent: "omp" }];
	agents.apply("f1", { state: "working", agent: "omp", work_dir: "/code/fix" });
	expect(feed.map((e) => e.worktreeId)).toEqual(["fix"]);
});
