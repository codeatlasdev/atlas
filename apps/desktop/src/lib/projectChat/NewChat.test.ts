// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The first screen of a worktree with nothing open: the words reach the chat it creates, or come back to the box.
import { afterAll, afterEach, beforeEach, expect, test } from "bun:test";
import { flushSync, mount, unmount } from "svelte";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const calls = [];
let refuse = false;
let refuseMode = false;
let known = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name, raw = {}) => {
		if (name === "computers_list") return { computers: [] };
		if (name !== "host_call") return name === "git_files" ? [] : {};
		const { cmd, args } = raw;
		if (args && "conversation" in args && args.conversation !== "new-1") return {};
		calls.push([cmd, args]);
		if (cmd === "chat_models") return { engines: known };
		if (cmd === "chat_sessions") return { sessions: [], more: false };
		if (cmd === "chat_open") {
			if (refuse) throw { code: "chat.store", message: "no room" };
			return {
				conversation: "new-1",
				agent: "claude",
				cwd: "/w/shop",
				capabilities: {},
				options: {},
				queue: { items: [], paused: false },
				asks: [],
			};
		}
		if (cmd === "chat_options") {
			if (refuseMode) throw { code: "chat.mode", message: "not that one" };
			return { options: args };
		}
		if (cmd === "chat_since") return { gen: 1, seq: 0, events: [] };
		if (cmd === "chat_send") return { state: "accepted", queued: false };
		return {};
	},
	Channel: class {},
}));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("DropdownMenu", "DropdownMenu/DropdownMenuItem", "Popover");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { computers } = await import("#lib/computers/computers.svelte.ts");
const { default: NewChat } = await import("./NewChat.svelte");

const saved = { doc: { ...ws.doc }, projects: store.projects, list: agents.list };
const { ready, list, remembered } = computers;
afterAll(() => {
	Object.assign(ws.doc, saved.doc);
	store.projects = saved.projects;
	agents.list = saved.list;
	Object.assign(computers, { ready, list, remembered });
});
let target, view;
beforeEach(() => {
	calls.length = 0;
	refuse = refuseMode = false;
	known = {};
	localStorage.clear();
	// Only this computer: nothing asks where to run.
	Object.assign(computers, { ready: true, list: [], remembered: undefined });
	agents.list = [{ id: "claude", label: "Claude Code", installed: true, chat: true }];
	const icon = { kind: "emoji", value: "🛒" };
	store.projects = [
		{ id: "shop", name: "shop", kind: "project", root: "/w/shop", parent: null, identity: { icon } },
	];
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {} });
	ws.doc.worktrees = [{ id: "shop", repoId: "shop", name: "shop", path: "/w/shop", isMain: true }];
	target = document.createElement("div");
	document.body.append(target);
	view = flushSync(() => mount(NewChat, { target, props: { worktreeId: "shop", agent: "claude" } }));
});
afterEach(() => (unmount(view), target.remove()));

const box = () => target.querySelector("textarea");
function say(words) {
	box().value = words;
	box().dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	box().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
}
const sent = () => calls.filter(([c]) => c === "chat_send");

test("looking at the screen creates nothing; Enter opens one chat and its words arrive there once", async () => {
	expect(calls.map(([c]) => c)).not.toContain("chat_open");
	say("fix the cart");
	await until(() => sent().length, "the message");
	expect(sent().map(([, a]) => [a.conversation, a.text])).toEqual([["new-1", "fix the cart"]]);
	expect(ws.tabsOf("shop").filter((t) => t.kind === "chat")).toHaveLength(1);
});

test("a chat that could not be opened gives the words back", async () => {
	refuse = true;
	say("fix the cart");
	await until(() => calls.some(([c]) => c === "chat_open") && box().value, "the words back");
	expect([box().value, sent()]).toEqual(["fix the cart", []]);
});

// Judged 2027-01-01: a new chat did not say what the agent may do without asking until after the first message.
test("the permission mode is on screen before the first message, and nothing is sent when it is refused", async () => {
	known = { claude: { status: "ok", models: [], modes: ["manual", "plan"], mode: "plan" } };
	unmount(view);
	view = flushSync(() => mount(NewChat, { target, props: { worktreeId: "shop", agent: "claude" } }));
	// The model's is before it.
	const mode = () => [...target.querySelectorAll(".chat-pill")].at(-1);
	const pill = () => mode()?.querySelector(".name")?.textContent;
	await until(() => pill() === "Only plans", "the mode it starts in");
	mode().click();
	await until(() => document.querySelector('[role="menuitem"]'), "the modes");
	[...document.querySelectorAll('[role="menuitem"]')]
		.find((i) => i.textContent.includes("Asks before"))
		.click();
	await until(() => pill() === "Asks before acting", "the one picked");

	refuseMode = true;
	say("fix the cart");
	await until(() => calls.some(([c]) => c === "chat_options") && box().value, "the words back");
	expect(sent()).toEqual([]);

	refuseMode = false;
	say("fix the cart");
	await until(() => sent().length, "the message");
	expect(calls.findLast(([c]) => c === "chat_options")[1].mode).toBe("manual");
});

// Reported 2027-01-01: a new chat showed only the engine and asked for a model, whatever its settings said.
test("the model the engine is set up for here is on screen and is left to it; only a change is sent", async () => {
	const engine = (model, other) => ({
		status: "ok",
		models: [model, other].map((id) => ({ id, label: id, efforts: ["low", "high"] })),
		default: { model, effort: "low" },
	});
	known = { claude: engine("Big", "Small"), omp: engine("Plan", "Quick") };
	unmount(view);
	view = flushSync(() => mount(NewChat, { target, props: { worktreeId: "shop", agent: "claude" } }));
	const pill = () => target.querySelector(".chat-pill .name")?.textContent;
	await until(() => pill() === "Big", "the model it is set up for");
	expect(calls.findLast(([c]) => c === "chat_models")[1].cwd).toBe("/w/shop");
	say("fix the cart");
	await until(() => sent().length, "the message");
	expect(calls.filter(([c]) => c === "chat_options")).toEqual([]);

	// Another engine is one press on its logo: its own model, nothing to pick.
	target.querySelector(".chat-pill").click();
	await until(() => document.querySelector(".rail button:nth-child(2)"), "the engines");
	document.querySelector(".rail button:nth-child(2)").click();
	flushSync();
	expect(pill()).toBe("Plan");
});
