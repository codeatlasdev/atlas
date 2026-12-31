// @ts-nocheck bun test runtime types are not part of the app tsconfig
// At 1024 px with bigger text the header cut names with no way to read the rest: a segment of the breadcrumb that can
// be cut says its whole name on hover.
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async () => null,
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async () => () => {},
	emit: async () => {},
}));
await mockModule(
	"#lib/shell/ProjectIcon.svelte",
	async () => await import("../../../test/ProjectIconStub.svelte"),
	{ real: false },
);
await (await import("../../../test/uiKit.ts")).useRealKit("Tooltip");
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: Crumbs } = await import("./Crumbs.svelte");

test("the header says the project in full on hover, and the branch of a worktree instead of the worktree", () => {
	const projects = store.projects;
	const worktrees = ws.doc.worktrees;
	store.projects = [
		{ id: "r", name: "a-project-with-a-long-name", root: "/r" },
		{ id: "w", name: "a-worktree", root: "/w", parent: "r" },
	];
	ws.doc.worktrees = [
		{ id: "r", repoId: "r", path: "/r", name: "r", isMain: true },
		{
			id: "w",
			repoId: "r",
			path: "/w",
			name: "a-worktree",
			branch: "fix/cart",
			isMain: false,
		},
	];
	ws.select("w");
	store.selected = "w";
	const target = document.body.appendChild(document.createElement("div"));
	const app = flushSync(() => mount(Crumbs, { target }));
	try {
		const title = (selector) =>
			target.querySelector(selector)?.getAttribute("title");
		expect(title("button.seg.space")).toBe("a-project-with-a-long-name");
		expect(target.querySelector("button.seg.branch").textContent.trim()).toBe(
			"fix/cart",
		);
		expect(target.textContent).not.toContain("a-worktree");
	} finally {
		unmount(app);
		target.remove();
		store.projects = projects;
		ws.doc.worktrees = worktrees;
	}
});

test("the project's name goes up to the project's page, also from its own window", () => {
	const { projects, selected } = store;
	const { worktrees } = ws.doc;
	store.projects = [{ id: "r", name: "shop", root: "/r" }];
	ws.doc.worktrees = [
		{ id: "r", repoId: "r", path: "/r", name: "r", isMain: true },
	];
	ws.select("r");
	store.selected = "r";
	ws.view = "worktree";
	const target = document.body.appendChild(document.createElement("div"));
	const app = flushSync(() => mount(Crumbs, { target }));
	try {
		target.querySelector("button.seg.space").click();
		expect(ws.view).toBe("project");
	} finally {
		unmount(app);
		target.remove();
		ws.view = "worktree";
		store.projects = projects;
		store.selected = selected;
		ws.doc.worktrees = worktrees;
	}
});
