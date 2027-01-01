// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Who is in a channel can change after it is made, and one whose chat is closed is not lost by it.
import { afterEach, expect, test } from "bun:test";
import { flushSync, mount, unmount } from "svelte";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const calls = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name, raw = {}) => {
		if (name !== "host_call") return {};
		calls.push([raw.cmd, raw.args]);
		if (raw.cmd === "info") return { caps: ["channels"] };
		if (raw.cmd === "channel_list") return { channels: [] };
		if (raw.cmd === "agents")
			return {
				agents: [
					{
						item: "pane:t9:claude",
						name: "Fix the cart",
						engine: "claude",
						project: "/w/shop",
						worktree: "fix-cart",
					},
					// A folder of the same name elsewhere is another project.
					{ item: "pane:t8:claude", name: "Elsewhere", engine: "claude", project: "/other/shop" },
				],
			};
		return {};
	},
	Channel: class {},
}));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.useRealKit("Button", "Dialog", "TextField");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { channels } = await import("./channels.svelte.ts");
const { default: NewChannel } = await import("./NewChannel.svelte");

let view, target;
const before = store.projects;
afterEach(() => {
	unmount(view);
	target.remove();
	channels.creating = null;
	store.projects = before;
});

test("changing who is in a channel keeps its name and sends who is left", async () => {
	store.projects = [{ id: "shop", name: "shop", kind: "project", root: "/w/shop", parent: null }];
	const member = (item, name) => ({ item, name, handle: name, agent: "claude", state: "ended" });
	target = document.createElement("div");
	document.body.append(target);
	view = flushSync(() => mount(NewChannel, { target, props: {} }));
	channels.edit("/w/shop", {
		id: "a1",
		name: "Release",
		members: [member("chat:one", "One"), member("chat:two", "Two")],
		last: [],
		waiting: 0,
	});
	const button = (name) =>
		[...document.querySelectorAll("button")].find((b) => b.textContent.trim().endsWith(name));
	await until(() => button("Two"), "both of them");
	expect(button("One").getAttribute("aria-pressed")).toBe("true");
	button("Two").click();
	flushSync();
	button("Save").click();
	await until(() => calls.some(([c]) => c === "channel_update"), "the change");
	expect(calls.find(([c]) => c === "channel_update")[1]).toMatchObject({
		id: "a1",
		name: "Release",
		members: ["chat:one"],
	});
	await until(() => channels.creating === null, "the dialog to close");
});

test("an agent in a terminal of the project is offered with where it runs, and joins by its pane", async () => {
	const { ws } = await import("#lib/stores/workspace.svelte.ts");
	const doc = ws.doc;
	store.projects = [{ id: "shop", name: "shop", kind: "project", root: "/w/shop", parent: null }];
	ws.doc = {
		...doc,
		worktrees: [{ id: "w1", repoId: "shop", name: "shop", path: "/w/shop", branch: "feat-cart" }],
		tabs: [
			{
				id: "t7",
				worktreeId: "w1",
				kind: "terminal",
				agent: "codex",
				pty: "p1",
				label: "Codex",
				createdAt: 1,
			},
		],
	};
	calls.length = 0;
	target = document.createElement("div");
	document.body.append(target);
	view = flushSync(() => mount(NewChannel, { target, props: {} }));
	channels.create("/w/shop", [], "Ship");
	try {
		const row = () => [...document.querySelectorAll("button[aria-pressed]")].at(0);
		await until(() => row(), "the terminal agent");
		expect(row().textContent).toContain("feat-cart");
		row().click();
		flushSync();
		[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Create channel").click();
		await until(() => calls.some(([c]) => c === "channel_create"), "the new channel");
		expect(calls.find(([c]) => c === "channel_create")[1].members).toEqual(["pane:t7:codex"]);
	} finally {
		ws.doc = doc;
	}
});

test("a live agent no tab here shows is offered too, and one of another project is not", async () => {
	store.projects = [{ id: "shop", name: "shop", kind: "project", root: "/w/shop", parent: null }];
	target = document.createElement("div");
	document.body.append(target);
	view = flushSync(() => mount(NewChannel, { target, props: {} }));
	channels.create("/w/shop", [], "Ship");
	const rows = () => [...document.querySelectorAll("button[aria-pressed]")].map((b) => b.textContent);
	await until(() => rows().length, "the agent hostd lists");
	expect(rows()).toHaveLength(1);
	expect(rows()[0]).toContain("Fix the cart");
	expect(rows()[0]).toContain("fix-cart");
});
