// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** A project chat's news to a person elsewhere, a failed message said again, and what came back from a terminal. */
import { expect, test } from "bun:test";
import { Conversation } from "./conversation.ts";
import { noticeTracker } from "./notices.ts";

const now = (over = {}) => ({
	synced: true,
	running: false,
	asks: [],
	trust: false,
	phase: "done",
	said: "",
	...over,
});

test("what was so when the record was first read is not news; what happens after is, once", () => {
	const news = noticeTracker();
	expect(news(now({ synced: false, running: true }))).toEqual([]);
	expect(news(now({ running: true, asks: [{ id: "old", kind: "question", tool: "Ask" }] }))).toEqual([]);
	const asks = [
		{ id: "old", kind: "question", tool: "Ask" },
		{ id: "q", kind: "question", tool: "Ask", title: "Which?" },
		{ id: "a", kind: "approval", tool: "Bash" },
	];
	expect(news(now({ running: true, asks }))).toEqual([
		{ kind: "asks", said: "Which?" },
		{ kind: "decision", said: "Bash" },
	]);
	expect(news(now({ running: true, asks }))).toEqual([]);
	expect(news(now({ said: "Done." }))).toEqual([{ kind: "finished", said: "Done." }]);
	expect(news(now())).toEqual([]);
});

test("a turn the person stopped tells nothing; a folder to trust is a decision", () => {
	const news = noticeTracker();
	news(now({ running: true }));
	expect(news(now({ phase: "cancelled" }))).toEqual([]);
	expect(news(now({ trust: true }))).toEqual([{ kind: "decision", said: "" }]);
	expect(news(now({ trust: true }))).toEqual([]);
});

const words = {
	error: (e) => e.code ?? String(e),
	offline: () => false,
	turnFailed: (why, agent) => `${agent}: ${why}`,
	trustFirst: () => "trust",
};
const line = (seq, event, extra = {}) => ({
	ev: "chat_run",
	conversation: "c",
	turn: "t",
	seq,
	gen: 1,
	ts: seq,
	event,
	...extra,
});

test("a failed message is said again as a new one, and a terminal's turn is marked", async () => {
	const sent = [];
	const log = [
		line(1, { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } }),
		line(2, { type: "notice", code: "turn_failed", params: { why: "limit" } }),
		line(3, { type: "phase", phase: "failed" }),
		line(
			4,
			{ type: "phase", phase: "running" },
			{ turn: "h", terminal: true, prompt: { client_id: "h", text: "there" } },
		),
	];
	const call = async (cmd, args) => {
		if (cmd === "chat_send") return (sent.push(args), { state: "accepted" });
		if (cmd === "chat_since") return { gen: 1, events: log };
		return {
			conversation: "c",
			agent: "claude",
			cwd: "/w",
			capabilities: {},
			options: {},
			queue: { items: [], paused: false },
			asks: [],
		};
	};
	const held = new Map();
	const store = {
		getItem: (k) => held.get(k) ?? null,
		setItem: (k, v) => void held.set(k, v),
		removeItem: (k) => void held.delete(k),
	};
	const chat = new Conversation("c", call, words, () => {}, store);
	await chat.open();
	expect(chat.turns.map((t) => [t.input.id, t.input.terminal])).toEqual([
		["t", undefined],
		["h", true],
	]);
	expect(chat.turns[0].input.error).toEqual({ title: "claude: limit", detail: "limit" });
	await chat.again("t");
	expect(sent.map((a) => a.text)).toEqual(["go"]);
	expect(sent[0].client_id).not.toBe("t");
});
