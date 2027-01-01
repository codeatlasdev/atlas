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
