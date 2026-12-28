// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The sentence of the mistake is on screen without opening anything: only the raw text is folded.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) =>
		cmd === "config_read"
			? { text: "services:\n  web:\n    porta: 3000\n", path: "/p/atlas.yaml" }
			: [{ path: "services.web.porta", message: "unknown field (did you mean 'port'?)" }],
}));
await (await import("../../../test/uiKit.ts")).useRealKit("Button");
const { flushSync, mount, unmount } = await import("svelte");
const { default: ConfigProblem } = await import("./ConfigProblem.svelte");
const { until } = await import("../../../test/until.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { configSeek } = await import("./configSeek.svelte.ts");

let done = () => {};
afterEach(() => done());

test("a broken atlas.yaml says its first mistake and line without a click", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const project = { id: "p", error: "atlas.yaml: raw text" };
	const app = flushSync(() => mount(ConfigProblem, { target, props: { project } }));
	done = () => (unmount(app), target.remove());
	await until(() => target.querySelector(".said"), "the sentence of the mistake");
	expect(target.querySelector("b").textContent).toBe("atlas.yaml has a mistake on line 3");
	expect(target.querySelector(".said").textContent.replace(/\s+/g, " ").trim()).toBe(
		"services.web.porta: unknown field (did you mean 'port'?)",
	);
	expect(target.querySelector("details").open).toBe(false);
});

test("its button opens the config tab of the project's workspace, asking for the line", async () => {
	ws.doc.worktrees.push({ id: "w-broken", repoId: "p", path: "/p", name: "main" });
	ws.doc.selected = "w-broken";
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(ConfigProblem, { target, props: { project: { id: "p", error: "atlas.yaml: raw text" } } }),
	);
	done = () => (
		unmount(app),
		target.remove(),
		(ws.doc.worktrees = []),
		(ws.doc.tabs = []),
		(ws.doc.groups = [])
	);
	await until(() => target.querySelector(".said"), "the sentence of the mistake");
	target.querySelector("button").click();
	expect(ws.doc.tabs.map((t) => t.kind)).toContain("config");
	expect(configSeek.value).toEqual({ project: "p", line: 3 });
});
