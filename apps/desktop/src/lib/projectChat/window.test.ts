// @ts-nocheck bun test runtime types are not part of the app tsconfig
// What the window does around a project conversation: choosing, moving to the terminal, engines and pictures.
import { afterEach, expect, test } from "bun:test";
import { flushSync, mount, unmount } from "svelte";
import { until } from "../../../test/until.ts";
import { tauriMock } from "../../../test/tauri.ts";

const calls = [];
let answers = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name, raw = {}) => {
		// hostd's commands all cross as `host_call`.
		const [cmd, args] = name === "host_call" ? [raw.cmd, raw.args] : [name, raw];
		calls.push([cmd, args]);
		return answers[cmd]?.(args) ?? {};
	},
}));

// Imported after the mock: a static import would bind the real Tauri API first.
const { asChat, engines, loadEngines, liveChat, releaseChat, toTerminal } = await import("./chats.svelte.ts");
const AskDialog = (await import("#lib/components/AskDialog.svelte")).default;
const { createPictureCache } = await import("./pictureCache.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const sent = (cmd) => calls.filter((c) => c[0] === cmd).map((c) => c[1]);
afterEach(() => {
	calls.length = 0;
	answers = {};
});

test("closing the first chat-or-terminal question saves nothing and starts nothing", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const dialog = mount(AskDialog, { target });
	const tab = asChat("w", "claude", { ask: true });
	await until(() => ask.current, "the question");
	flushSync();
	// Chat and terminal are drawn, chat first.
	expect([...target.ownerDocument.querySelectorAll("figure b")].map((b) => b.textContent)).toEqual([
		"Chat",
		"Terminal",
	]);
	document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
	await until(() => !ask.current, "Escape to close it");
	expect(await tab).toBeUndefined();
	unmount(dialog);
	target.remove();
	expect(calls.map((c) => c[0]).filter((c) => /patch/.test(c))).toEqual([]);
});

test("an engine whose probe failed is not 'not installed', and is asked again", async () => {
	answers.chat_models = ({ refresh }) => ({
		engines: { codex: refresh ? { status: "failed", why: "slow" } : { status: "signed_out" } },
	});
	await loadEngines();
	expect(sent("chat_models").map((a) => a.refresh)).toEqual([false, true]);
	expect(engines.list.map((e) => e.state)).toEqual(["failed"]);
});

test("after this turn: hostd is told to wait, and a change of mind takes the session back", async () => {
	const tab = { id: "t", kind: "chat", agent: "claude", conversation: "move" };
	ws.doc.tabs.push(tab);
	answers.chat_release = () => ({ argv: ["claude"], cwd: "/w" });
	answers.chat_open = () => ({
		capabilities: {},
		options: {},
		queue: { items: [], paused: false },
		asks: [],
	});
	answers.chat_since = () => ({ gen: 1, events: [] });
	await toTerminal(tab, "wait", () => true);
	expect(sent("chat_release")[0].running).toBe("wait");
	expect(sent("chat_open")[0].peek).toBe(false);
	expect(tab.kind).toBe("chat");
	ws.doc.tabs.splice(ws.doc.tabs.indexOf(tab), 1);
});

test("a conversation is let go with its last tab, not while one still shows it", () => {
	const tab = { id: "t", kind: "chat", conversation: "kept" };
	ws.doc.tabs.push(tab);
	const live = liveChat("kept");
	releaseChat("kept");
	expect(liveChat("kept")).toBe(live);
	ws.doc.tabs.splice(ws.doc.tabs.indexOf(tab), 1);
	releaseChat("kept");
	expect(liveChat("kept")).not.toBe(live);
});

test("picture URLs stay within their bound and go with their conversation", async () => {
	const revoked = [];
	const revoke = URL.revokeObjectURL;
	URL.revokeObjectURL = (u) => void revoked.push(u);
	try {
		const cache = createPictureCache(10);
		const read = async () => new Blob(["123456"]);
		const first = await cache.get("a:1", read);
		const second = await cache.get("b:2", read);
		// Revocation runs on the URL's own promise.
		await first;
		expect(revoked).toEqual([first]);
		expect(await cache.get("b:2", read)).toBe(second);
		cache.release("b:");
		// Revocation runs on the URL's own promise.
		await first;
		expect(revoked).toEqual([first, second]);
		// Asked again, it is read again.
		expect(await cache.get("a:1", read)).not.toBe(first);
	} finally {
		URL.revokeObjectURL = revoke;
	}
});
