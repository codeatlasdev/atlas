// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The client over wire shapes taken from a hostd record.
import { expect, test } from "bun:test";
import { Conversation } from "./conversation.ts";

const words = { error: String, offline: () => false, turnFailed: () => "failed", trustFirst: () => "trust" };
const store = { getItem: () => null, setItem: () => {} };
const line = (seq, gen, turn, event, extra = {}) => ({
	ev: "chat_run",
	conversation: "c",
	seq,
	gen,
	turn,
	ts: 100 + seq,
	event,
	...extra,
});
const ran = (text) => ({ prompt: { client_id: text, text } });

// After a turn is cut hostd numbers anew (`gen`) and keeps the older lines in the record.
test("a record that was numbered anew after a cut turn still shows every turn", async () => {
	const events = [
		line(1, 7, "a", { type: "phase", phase: "running" }, ran("first")),
		line(2, 7, "a", { type: "phase", phase: "done" }),
		line(3, 7, "b", { type: "phase", phase: "running" }, ran("second")),
		line(4, 9, "b", { type: "notice", code: "session_restarted", params: {} }),
		line(5, 9, "b", { type: "phase", phase: "failed" }),
	];
	const view = { conversation: "c", agent: "omp", cwd: "/w", running: false, released: false };
	const call = async (cmd) =>
		cmd === "chat_since"
			? { gen: 9, events }
			: {
					...view,
					capabilities: {},
					options: {},
					queue: { items: [], paused: false },
					draft: null,
					asks: [],
				};
	const chat = new Conversation("c", call, words, () => {}, store);
	await chat.open();
	expect(chat.turns.map((t) => t.input.sent?.text)).toEqual(["first", "second"]);
	expect(chat.turns[1].input.cut).toBe(true);
});

test("two messages refused for trust show one card, on the newest", async () => {
	const view = { conversation: "c", agent: "claude", cwd: "/w", running: false, released: false };
	const call = async (cmd) => {
		if (cmd === "chat_send")
			throw Object.assign(new Error("trust"), {
				code: "chat.folder_not_trusted",
				args: { folder: "/w", digest: "d", runs: [] },
			});
		return cmd === "chat_since"
			? { gen: 1, events: [] }
			: {
					...view,
					capabilities: {},
					options: {},
					queue: { items: [], paused: false },
					draft: null,
					asks: [],
				};
	};
	const chat = new Conversation("c", call, words, () => {}, store);
	await chat.open();
	await chat.send("one");
	await chat.send("two");
	expect(chat.turns.map((t) => !!t.input.trust && !t.input.trustBelow)).toEqual([false, true]);
});

// #1573: hostd drops a push it cannot queue and sends it once. With nothing after it, the turn stayed "running".
test("a running turn that goes quiet takes the lines that never arrived from the record", async () => {
	const all = [
		line(1, 7, "a", { type: "phase", phase: "running" }, ran("first")),
		line(2, 7, "a", { type: "phase", phase: "done" }),
	];
	let has = 1;
	const view = { conversation: "c", agent: "omp", cwd: "/w", running: true, released: false };
	const call = async (cmd, args) =>
		cmd === "chat_since"
			? { gen: 7, events: all.slice(0, has).filter((e) => e.seq > args.seq) }
			: {
					...view,
					capabilities: {},
					options: {},
					queue: { items: [], paused: false },
					draft: null,
					asks: [],
				};
	let due;
	const later = (_ms, run) => ((due = run), () => (due = undefined));
	const chat = new Conversation(
		"c",
		call,
		words,
		() => {},
		store,
		async () => {},
		later,
	);
	await chat.open();
	expect(chat.running).toBe("a");
	has = 2;
	due();
	await Bun.sleep(0);
	expect(chat.running).toBeUndefined();
	// A chat at rest asks for nothing.
	expect(due).toBeUndefined();
});
