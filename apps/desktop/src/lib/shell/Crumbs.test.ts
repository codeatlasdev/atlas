// @ts-nocheck bun test runtime types are not part of the app tsconfig
// At 1024 px with bigger text the header showed "main che…" with no way to read the rest (pt-BR "checkout principal"
// too): a segment of the breadcrumb that can be cut says its whole name on hover.
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { m } from "#lib/i18n/m.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null, Channel: class {} }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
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

test("the project and worktree names of the header can be read in full on hover", () => {
	const projects = store.projects;
	const worktrees = ws.doc.worktrees;
	store.projects = [{ id: "r", name: "a-project-with-a-long-name", root: "/r" }];
	ws.doc.worktrees = [{ id: "r", repoId: "r", path: "/r", name: "r", isMain: true }];
	ws.select("r");
	store.selected = "r";
	const target = document.body.appendChild(document.createElement("div"));
	const app = flushSync(() => mount(Crumbs, { target }));
	try {
		const title = (selector) => target.querySelector(selector)?.getAttribute("title");
		expect(title("button.seg.wt")).toBe(m.workbench_agent_where_main());
		expect(title("button.seg.space")).toBe("a-project-with-a-long-name");
	} finally {
		unmount(app);
		target.remove();
		store.projects = projects;
		ws.doc.worktrees = worktrees;
	}
});
