// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The faults of atlas#1544's app review: words and pictures a person gave are never dropped by the app.
import { expect, test } from "bun:test";
import { viewTurn } from "#lib/chat/view.ts";
import { until } from "../../../test/until.ts";
import { Conversation } from "./conversation.ts";

const words = {
	error: (e) => e.code ?? String(e),
	offline: (e) => e.code === "hostd.closed",
	turnFailed: () => "failed",
	trustFirst: () => "trust",
};
const disk = () => {
	const held = new Map();
	const writes = [];
	return {
		writes,
		getItem: (k) => held.get(k) ?? null,
		setItem: (k, v) => void (writes.push(k), held.set(k, v)),
		removeItem: (k) => void held.delete(k),
	};
};
const view = (over = {}) => ({
	conversation: "c",
	agent: "claude",
	cwd: "/w",
	running: false,
	released: false,
	capabilities: { images: true },
	options: {},
	queue: { items: [], paused: false },
	draft: null,
	asks: [],
	...over,
});
const line = (seq, turn, event, extra = {}, gen = 1) => ({
	ev: "chat_run",
	conversation: "c",
	turn,
	seq,
	gen,
	ts: 1000 + seq,
	event,
	...extra,
});
const running = { type: "phase", phase: "running" };
const done = { type: "phase", phase: "done" };
const said = (id, text) => ({ prompt: { client_id: id, text } });
const fail = (code, args) => () => {
	throw Object.assign(new Error(code), { code, args });
};

/** A hostd whose answers the test changes as it goes. */
function host(answers = {}, store = disk()) {
	const calls = [];
	const h = { gen: 1, log: [], view: view(), ...answers };
	const call = async (cmd, args) => {
		calls.push([cmd, structuredClone(args)]);
		if (h[cmd]) return h[cmd](args);
		if (cmd === "chat_open") return h.view;
		if (cmd === "chat_since") return { gen: h.gen, events: h.log };
		if (cmd === "chat_send") return { state: "accepted", queued: false };
		return {};
	};
	const make = () =>
		new Conversation(
			"c",
			call,
			words,
			() => {},
			store,
			async () => {},
		);
	const sent = (cmd) => calls.filter((c) => c[0] === cmd).map((c) => c[1]);
	return { h, calls, sent, store, make };
}
const bubbles = (c) => c.turns.map((t) => [t.input.sent?.text, t.input.sent?.state]);

test("a message hostd never had is still there after a new numbering, and after the app restarts", async () => {
	const { h, make, sent } = host({ log: [line(1, "a", running, said("a", "first")), line(2, "a", done)] });
	const chat = make();
	await chat.open();
	h.chat_send = fail("hostd.closed");
	await chat.send("precious words");
	h.gen = 2;
	h.log = h.log.map((l) => ({ ...l, gen: 2 }));
	await chat.open();
	expect(bubbles(chat)).toEqual([
		["first", undefined],
		["precious words", "unknown"],
	]);
	const after = make();
	await after.open();
	expect(bubbles(after).at(-1)).toEqual(["precious words", "unknown"]);
	// Nothing is sent again by itself; Retry uses the same id, so hostd takes it once.
	expect(sent("chat_send")).toHaveLength(1);
	delete h.chat_send;
	await after.retry(after.turns.at(-1).input.id);
	expect(sent("chat_send")[1].client_id).toBe(sent("chat_send")[0].client_id);
});

test("every message behind the trust card is sent after the yes, in order, once", async () => {
	let trusted = false;
	const { h, make, sent } = host();
	h.chat_send = () => (trusted ? { state: "accepted" } : fail("chat.folder_not_trusted", { runs: [] })());
	h.chat_trust = () => ((trusted = true), {});
	const chat = make();
	await chat.open();
	await chat.send("first");
	await chat.send("second");
	await chat.trust(true);
	expect(sent("chat_send").map((a) => a.text)).toEqual(["first", "second", "first", "second"]);
	expect(chat.turns.filter((t) => t.input.trust)).toEqual([]);
	await chat.trust(true);
	expect(sent("chat_send")).toHaveLength(4);
});

test("Not now gives back every waiting message with its pictures", async () => {
	const { h, make } = host();
	h.chat_send = fail("chat.folder_not_trusted", { runs: [] });
	h.chat_picture_put = () => ({ hash: "h1" });
	const chat = make();
	await chat.open();
	await chat.send("look", [{ id: "1", name: "a", url: "data:image/png;base64,QUJD" }]);
	await chat.send("and this");
	const back = await chat.trust(false);
	expect(back.text).toBe("look\nand this");
	expect(back.images.map((i) => i.url)).toEqual(["data:image/png;base64,QUJD"]);
	expect(chat.turns).toEqual([]);
});

test("a question open when hostd died is closed with its turn: what is typed is a message again", async () => {
	const ask = { id: "q", kind: "question", tool: "Ask", questions: [{ id: "a", question: "Which?" }] };
	const { make } = host({
		gen: 2,
		log: [
			line(1, "t", running, said("t", "hi"), 2),
			line(2, "t", { type: "approval_held", req: "q", tool: "Ask" }, { ask }, 2),
			line(3, "t", { type: "phase", phase: "waiting", on: "question" }, {}, 2),
			line(4, "t", { type: "notice", code: "session_restarted", params: {} }, {}, 2),
			line(5, "t", { type: "phase", phase: "failed" }, {}, 2),
		],
	});
	const chat = make();
	await chat.open();
	expect(chat.question()).toBeUndefined();
	expect(chat.turns[0].input.ask).toBeUndefined();
});

test("an answer that fails keeps the words and can be given again", async () => {
	const ask = { id: "q", kind: "question", tool: "Ask", questions: [{ id: "a", question: "Which?" }] };
	const { h, make, sent } = host({
		log: [
			line(1, "t", running, said("t", "hi")),
			line(2, "t", { type: "approval_held", req: "q", tool: "Ask" }, { ask }),
			line(3, "t", { type: "phase", phase: "waiting", on: "question" }),
		],
	});
	const chat = make();
	await chat.open();
	h.chat_answer = fail("hostd.unanswered");
	await expect(chat.reply("q", { a: ["typed answer"] })).rejects.toThrow();
	await expect(chat.reply("q", { a: ["typed again"] })).rejects.toThrow();
	expect(sent("chat_answer").map((a) => a.answer.answers.a)).toEqual([["typed answer"], ["typed again"]]);
	// hostd no longer has the card: it goes, and the next Enter is a message.
	h.chat_answer = fail("chat.ask_gone");
	await expect(chat.reply("q", { a: ["typed"] })).rejects.toThrow();
	expect(chat.question()).toBeUndefined();
});

test.each([
	["takes a reason", true, [{ allow: false, reason: "use a branch" }], []],
	["takes none (or an older hostd)", undefined, [{ allow: false }], ["use a branch"]],
])("a no with words to an engine that %s", async (_, takes_reason, answers, messages) => {
	const ask = { id: "r", kind: "approval", tool: "Bash", takes_reason };
	const { h, make, sent } = host({
		log: [
			line(1, "t", running, said("t", "hi")),
			line(2, "t", { type: "approval_held", req: "r", tool: "Bash" }, { ask }),
		],
	});
	h.chat_answer = () => ({});
	h.chat_send = () => ({ state: "accepted", queued: true });
	const chat = make();
	await chat.open();
	await chat.deny("r", "use a branch");
	expect(sent("chat_answer").map((a) => a.answer)).toEqual(answers);
	expect(sent("chat_send").map((a) => a.text)).toEqual(messages);
});

test("a no that did not arrive sends no words after it and throws, so they stay in the box", async () => {
	const { h, make, sent } = host();
	h.chat_answer = fail("hostd.unanswered");
	const chat = make();
	await chat.open();
	await expect(chat.deny("r", "not this")).rejects.toThrow();
	expect(sent("chat_send")).toEqual([]);
});

test("each question of a turn keeps its own answer, from the record too", async () => {
	const card = (id, question, multi) => ({
		id,
		kind: "question",
		tool: "Ask",
		questions: [{ id: "a", question, multi, options: [{ label: "x" }, { label: "y" }] }],
	});
	const held = (seq, ask) => [
		line(seq, "t", { type: "approval_held", req: ask.id, tool: "Ask" }, { ask }),
		line(seq + 1, "t", { type: "phase", phase: "waiting", on: "question" }),
	];
	const answered = (seq, req, answers) => [
		line(seq, "t", { type: "approval_resolved", req, decision: "allow", source: "person" }, { answers }),
		line(seq + 1, "t", running),
	];
	const { make } = host({
		log: [
			line(1, "t", running, said("t", "hi")),
			...held(2, card("q1", "One?")),
			...answered(4, "q1", { a: "x" }),
			...held(6, card("q2", "Two?", true)),
			...answered(8, "q2", { a: ["x", "y"] }),
		],
	});
	const chat = make();
	await chat.open();
	expect(chat.turns[0].input.questions.map((q) => [q.question, q.multi, q.answer?.text])).toEqual([
		["One?", undefined, "x"],
		["Two?", true, "x, y"],
	]);
});

test("a picture goes to hostd in pieces and the message carries its hash", async () => {
	const { h, make, sent } = host();
	const bytes = "z".repeat(1_300_000);
	let pieces = 0;
	h.chat_picture_put = (a) => (a.last ? { hash: `h${++pieces}` } : { bytes: 1 });
	const chat = make();
	await chat.open();
	const picture = { id: "1", name: "a", url: `data:image/png;base64,${btoa(bytes)}` };
	await chat.keepDraft("see", [picture]);
	await chat.send("see", [picture]);
	const put = sent("chat_picture_put");
	expect(put.map((p) => [p.seq, p.last])).toEqual([
		[0, false],
		[1, false],
		[2, true],
	]);
	expect(put.map((p) => atob(p.data)).join("")).toBe(bytes);
	expect(sent("chat_send")[0].images).toEqual([{ mime: "image/png", hash: "h1" }]);
	expect(sent("chat_draft")[0].images).toEqual([{ mime: "image/png", hash: "h1" }]);
});

test("a picture hostd dropped is uploaded again, and an upgrading hostd is asked again", async () => {
	const { h, make, sent } = host();
	let puts = 0;
	const answers = ["chat.upgrading", "chat.picture_gone"];
	h.chat_picture_put = () => ({ hash: `h${++puts}` });
	h.chat_send = () => (answers.length ? fail(answers.shift(), { hash: "h1" })() : { state: "accepted" });
	const chat = make();
	await chat.open();
	await chat.send("see", [{ id: "1", name: "a", url: "data:image/png;base64,QUJD" }]);
	expect(sent("chat_send").map((a) => a.images[0].hash)).toEqual(["h1", "h1", "h2"]);
	expect(chat.turns[0].input.sent.state).toBeUndefined();
});

test("Edit on a queued message brings its pictures back before hostd's copy is removed", async () => {
	const queued = { client_id: "q", text: "later", images: [{ mime: "image/png", hash: "h" }] };
	const { h, make, sent } = host();
	h.view = view({ queue: { items: [queued], paused: false } });
	h.chat_picture = fail("hostd.closed");
	const chat = make();
	await chat.open();
	await expect(chat.takeQueued(chat.queue[0])).rejects.toThrow();
	expect(sent("chat_queue")).toEqual([]);
	h.chat_picture = () => ({ data: "QUJD" });
	expect((await chat.takeQueued(chat.queue[0])).map((i) => i.url)).toEqual(["data:image/png;base64,QUJD"]);
	expect(sent("chat_queue")[0].op).toEqual({ do: "remove", client_id: "q" });
});

test("a message hostd queued is on screen once", async () => {
	const { h, make } = host();
	h.chat_send = (a) => ({ state: "accepted", queued: a.text === "b" });
	const chat = make();
	await chat.open();
	const first = chat.send("a");
	const second = chat.send("b");
	await Promise.all([first, second]);
	expect(bubbles(chat)).toEqual([["a", undefined]]);
});

test("opening a long conversation writes the offline copy once, from its newest turns", async () => {
	const log = [];
	for (let t = 0; t < 300; t++) {
		const id = `t${t}`;
		log.push(line(log.length + 1, id, running, said(id, "x".repeat(3000))));
		log.push(line(log.length + 1, id, done));
	}
	const { h, make, store } = host({ log });
	const chat = make();
	await chat.open();
	expect(store.writes).toEqual(["atlas.chat.last"]);
	const kept = JSON.parse(store.getItem("atlas.chat.last"));
	expect(kept.lines.length).toBeLessThan(log.length);
	expect(kept.lines.at(-1).turn).toBe("t299");
	// It starts at a whole turn.
	expect(kept.lines[0].prompt).toBeDefined();
	h.chat_open = fail("hostd.closed");
	const away = new Conversation(
		"c",
		async (c) => h[c](),
		words,
		() => {},
		store,
	);
	await away.open();
	expect(away.turns.at(-1).input.id).toBe("t299");
});

test("two windows on one conversation: neither drops what the other has not sent, both see the queue and cards", async () => {
	const { h, make, store } = host();
	const one = make();
	const two = make();
	await one.open();
	await two.open();
	h.chat_send = fail("hostd.closed");
	await one.send("from one");
	await two.send("from two");
	await one.send("one again");
	const later = make();
	await later.open();
	expect(bubbles(later).map((b) => b[0])).toEqual(["from one", "from two", "one again"]);
	// The line of a message one window sent settles it in the other.
	const id = later.turns[1].input.id;
	const prompt = line(1, id, running, said(id, "from two"));
	two.push(prompt);
	one.push(prompt);
	const last = make();
	await last.open();
	expect(bubbles(last).map((b) => b[0])).toEqual(["from one", "one again"]);
	// A card answered in one window closes in the other.
	const ask = { id: "r", kind: "approval", tool: "Bash" };
	const held = line(2, id, { type: "approval_held", req: "r", tool: "Bash" }, { ask });
	one.push(held);
	two.push(held);
	const resolved = line(3, id, { type: "approval_resolved", req: "r", decision: "allow", source: "person" });
	one.push(resolved);
	two.push(resolved);
	expect([one.asks.size, two.asks.size]).toEqual([0, 0]);
	expect(store.getItem("atlas.chat.unsent.c")).toContain("one again");
});

// The record of a hostd killed while a card was open, in the order `ChatSession::cut` writes it (app run, case 1).
const cutRecord = (held, on) => {
	const notice = (code, params = {}) => ({ type: "notice", code, params });
	const events = [
		[running, said("t", "ask me which database")],
		[notice("message", { id: "t", state: "read" })],
		[{ type: "tool_started", call_id: "r", tool: "Read", summary: "a" }],
		[{ type: "tool_ended", call_id: "r", tool: "Read", ok: true }],
		[{ type: "tool_started", call_id: "k", tool: held.tool, summary: "b" }],
		[{ type: "approval_held", req: held.id, tool: held.tool }, { ask: held }],
		[{ type: "phase", phase: "waiting", on }],
		[notice("session_restarted")],
		[{ type: "approval_resolved", req: held.id, decision: "timeout", source: "none" }],
		[notice("message", { id: "t", state: "unknown" })],
		[{ type: "phase", phase: "failed" }],
	];
	return events.map(([event, extra], i) => line(i + 1, "t", event, extra, i < 7 ? 1 : 2));
};

test("a card open when the turn was cut is closed and says why, question or approval", async () => {
	const question = {
		id: "q",
		kind: "question",
		tool: "AskUserQuestion",
		questions: [{ id: "a", question: "Which?" }],
	};
	const approval = { id: "p", kind: "approval", tool: "Bash" };
	for (const [held, on] of [
		[question, "question"],
		[approval, "call"],
	]) {
		const { make } = host({ gen: 2, log: cutRecord(held, on).map((l) => ({ ...l, gen: 2 })) });
		const chat = make();
		await chat.open();
		const view = viewTurn(chat.turns[0].turn, chat.turns[0].input);
		expect(view.header.state).toBe("cut");
		expect(view.live).toBeUndefined();
		const card = view.blocks.find((b) => b.kind === held.kind);
		if (held === question) expect([card.open, card.cut]).toEqual([false, true]);
		else expect(card.item.decision).toBe("cut");
	}
});

test("a window that saw the cut happen closes the card too", async () => {
	const ask = {
		id: "q",
		kind: "question",
		tool: "AskUserQuestion",
		questions: [{ id: "a", question: "Which?" }],
	};
	const record = cutRecord(ask, "question");
	const { h, make } = host({ log: record.slice(0, 7) });
	const chat = make();
	await chat.open();
	h.gen = 2;
	h.log = record.map((l) => ({ ...l, gen: 2 }));
	await chat.open();
	const card = viewTurn(chat.turns[0].turn, chat.turns[0].input).blocks.find((b) => b.kind === "question");
	expect([card.open, card.cut]).toEqual([false, true]);
});

test("a lost piece of live text is read again from hostd, and the message goes on", async () => {
	const chunk = (offset, text) => ({
		ev: "chat_text",
		conversation: "c",
		turn: "t",
		message_id: "m",
		offset,
		text,
		after_seq: 1,
	});
	const start = line(1, "t", running, said("t", "hi"));
	const { h, make } = host({ log: [start] });
	const chat = make();
	await chat.open();
	h.chat_since = () => ({ gen: 1, events: [chunk(0, "one "), chunk(4, "two "), chunk(8, "three")] });
	chat.push(chunk(0, "one "));
	chat.push(chunk(8, "three"));
	await Promise.resolve();
	await Promise.resolve();
	const text = chat.turns[0].turn.items.find((i) => i.kind === "message").text;
	expect(text).toBe("one two three");
});

test("F2: a draft that is a message still unsent is not offered again, and hostd forgets it", async () => {
	const { h, make, sent } = host();
	h.chat_picture_put = () => ({ hash: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81" });
	h.chat_send = fail("hostd.closed");
	h.chat_draft = fail("hostd.closed");
	const chat = make();
	await chat.open();
	// Bytes 1, 2, 3: hostd names a picture by the SHA-256 of its bytes.
	await chat.send("see", [{ id: "1", name: "a", url: "data:image/png;base64,AQID" }]);
	delete h.chat_draft;
	const hash = "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81";
	const draft = (text) => ({ client_id: "", text, images: [{ mime: "image/png", hash }] });
	h.view = view({ draft: draft("see\n") });
	const after = make();
	await after.open();
	expect(await after.keptDraft()).toBeNull();
	expect(sent("chat_draft").at(-1)).toMatchObject({ text: "", images: [] });
	// Other words are a draft of their own.
	h.view = view({ draft: draft("see this too") });
	await after.open();
	expect((await after.keptDraft()).text).toBe("see this too");
});

test("F3: a Retry refused for trust shows the card on the turn already in the thread", async () => {
	let trusted = false;
	const { h, make, sent } = host({
		log: [
			line(1, "t", running, said("t", "go")),
			line(2, "t", { type: "notice", code: "message", params: { id: "t", state: "not_sent" } }),
			line(3, "t", { type: "phase", phase: "failed" }),
		],
	});
	h.chat_send = () => (trusted ? { state: "accepted" } : fail("chat.folder_not_trusted", { runs: [] })());
	h.chat_trust = () => ((trusted = true), {});
	const chat = make();
	await chat.open();
	await chat.retry("t");
	expect(chat.turns).toHaveLength(1);
	expect(chat.turns[0].input.trust).toBeDefined();
	// "Not now": the words are in the thread already, the box gets no copy.
	expect((await chat.trust(false)).text).toBe("");
	expect(chat.turns[0].input.trust).toBeUndefined();
	await chat.retry("t");
	await chat.trust(true);
	expect(sent("chat_send").at(-1)).toMatchObject({ client_id: "t", text: "go" });
	expect(chat.turns[0].input.trust).toBeUndefined();
});

test("F7: an Edit whose reply is lost keeps the words as an unsent message", async () => {
	const queued = { client_id: "q", text: "later", images: [{ mime: "image/png", hash: "h" }] };
	const { h, make } = host();
	h.view = view({ queue: { items: [queued], paused: false } });
	h.chat_picture = () => ({ data: "QUJD" });
	h.chat_queue = fail("hostd.closed");
	const chat = make();
	await chat.open();
	await expect(chat.takeQueued(chat.queue[0])).rejects.toThrow();
	// hostd had removed it: it says so, and the words are still here to send.
	chat.push(line(1, "", { type: "notice", code: "message", params: { id: "q", state: "not_sent" } }));
	h.view = view();
	const after = make();
	await after.open();
	expect(bubbles(after)).toEqual([["later", "failed"]]);
	expect(after.turns[0].input.id).not.toBe("q");
	// hostd never got the removal: the queue still has it, so there is one copy.
	h.view = view({ queue: { items: [queued], paused: false } });
	const again = make();
	await again.open();
	expect(bubbles(again)).toEqual([]);
});

test("F7: messages reach hostd one at a time, in the order Enter was pressed", async () => {
	const upload = Promise.withResolvers();
	const { h, make, sent } = host();
	h.chat_picture_put = () => upload.promise;
	const chat = make();
	await chat.open();
	const first = chat.send("first", [{ id: "1", name: "a", url: "data:image/png;base64,QUJD" }]);
	const second = chat.send("second");
	expect(bubbles(chat).map((b) => b[0])).toEqual(["first", "second"]);
	for (let i = 0; i < 20; i++) await Promise.resolve();
	expect(sent("chat_send")).toEqual([]);
	upload.resolve({ hash: "h" });
	await Promise.all([first, second]);
	expect(sent("chat_send").map((a) => a.text)).toEqual(["first", "second"]);
});

// #1574: the app reconnects while the successor of an updated hostd still waits for the old one.
test("a chat opened while hostd is being updated loads without an error", async () => {
	const { h, make } = host({ log: [line(1, "m1", running, said("m1", "go")), line(2, "m1", done)] });
	const answers = ["chat.upgrading"];
	h.chat_open = () => (answers.length ? fail(answers.shift())() : h.view);
	const chat = make();
	await chat.open();
	expect(chat.error).toBeUndefined();
	expect(chat.synced).toBe(true);
	expect(chat.turns).toHaveLength(1);
});

const working = [
	line(1, "a", running, said("a", "first")),
	line(2, "a", { type: "tool_started", call_id: "t", tool: "Read", summary: "a.ts" }),
	line(3, "a", { type: "tool_ended", call_id: "t", tool: "Read", ok: true }),
];
async function opened(log) {
	const { h, make, sent: of } = host({ log });
	const chat = make();
	await chat.open();
	return { chat, h, of };
}
const queueOf = (seq, items, steering = []) =>
	line(seq, "", { type: "notice", code: "queue", params: {} }, { queue: { items, paused: false, steering } });

// Reported 2026-12-31: Enter while the agent worked sent the words to a limbo; then the first message changed its text.
test("words said while the agent works are in sight from the key press, and join the talk where they were said", async () => {
	const { chat, h, of } = await opened(working);
	let answer;
	h.chat_steer = () => new Promise((done) => (answer = done));
	const going = chat.steer("use pnpm");
	expect(chat.waiting).toMatchObject([{ text: "use pnpm", going: "turn" }]);
	await until(() => answer, "the call");
	const id = of("chat_steer")[0].client_id;
	chat.push(queueOf(4, [{ client_id: id, text: "use pnpm" }], [id]));
	answer({ state: "accepted" });
	await going;
	expect(chat.waiting).toEqual([{ id, text: "use pnpm", going: "turn" }]);
	chat.push(line(5, "a", running, { prompt: { client_id: id, text: "use pnpm", steer: true } }));
	chat.push(queueOf(6, []));
	expect(chat.waiting).toEqual([]);
	expect(chat.turns).toHaveLength(1);
	expect(chat.turns[0].input.sent.text).toBe("first");
	const blocks = viewTurn(chat.turns[0].turn, chat.turns[0].input).blocks;
	expect(blocks.map((b) => [b.kind, b.sent?.text])).toEqual([
		["sent", "first"],
		["call", undefined],
		["sent", "use pnpm"],
	]);
});

test("a message for the queue is in sight before hostd has it, behind those that wait already", async () => {
	const { chat, h } = await opened([...working, queueOf(4, [{ client_id: "q", text: "then this" }])]);
	let answer;
	h.chat_send = () => new Promise((done) => (answer = done));
	const going = chat.send("and that");
	expect(chat.waiting.map((q) => [q.text, q.going])).toEqual([
		["then this", undefined],
		["and that", "host"],
	]);
	await until(() => answer, "the call");
	answer({ state: "accepted", queued: true });
	await going;
});

test("words hostd did not take leave the list: the box has them back", async () => {
	const { chat, h } = await opened(working);
	h.chat_steer = fail("hostd.closed");
	await expect(chat.steer("use pnpm")).rejects.toThrow();
	expect(chat.waiting).toEqual([]);
});

test("the newest message says how far it got, until something answers it", async () => {
	const { chat } = await opened([working[0]]);
	const receipt = () => viewTurn(chat.turns[0].turn, chat.turns[0].input).blocks[0].sent.receipt;
	expect(receipt()).toBe("sent");
	chat.push(line(2, "a", { type: "notice", code: "message", params: { id: "a", state: "read" } }));
	expect(receipt()).toBe("got");
	chat.push(line(3, "a", { type: "tool_started", call_id: "t", tool: "Read", summary: "a.ts" }));
	expect(receipt()).toBeUndefined();
});

// The chat's edge cases, 2026-12-31: nothing the person did may be left in between.
test("a stop hostd did not get is not 'Stopping' for ever", async () => {
	const { chat, h } = await opened(working);
	h.chat_stop = fail("hostd.closed");
	await chat.stop();
	expect(chat.turns[0].input.stopping).toBeFalsy();
	expect(chat.error).toBe("hostd.closed");
});

test("a message that did not go can be taken back with its pictures, and is then nowhere else", async () => {
	const { h, make, store } = host();
	h.chat_send = fail("chat.engine_missing");
	h.chat_picture_put = () => ({ hash: "h1" });
	const chat = make();
	await chat.open();
	await chat.send("see", [{ id: "1", name: "a", url: "data:image/png;base64,QUJD" }]);
	expect(bubbles(chat)).toEqual([["see", "failed"]]);
	const back = await chat.takeBack(chat.turns[0].input.id);
	expect([back.text, back.images.map((i) => i.url)]).toEqual(["see", ["data:image/png;base64,QUJD"]]);
	expect([bubbles(chat), chat.error]).toEqual([[], undefined]);
	expect(host({}, store).make().waiting).toEqual([]);
});

test("a queued message that was edited goes back to its place, not behind the others", async () => {
	const { chat, h, of } = await opened([
		...working,
		queueOf(4, [
			{ client_id: "q1", text: "one" },
			{ client_id: "q2", text: "two" },
		]),
	]);
	h.chat_send = () => ({ state: "accepted", queued: true });
	await chat.takeQueued(chat.queue[0]);
	chat.push(queueOf(5, [{ client_id: "q2", text: "two" }]));
	await chat.send("one, better");
	const id = of("chat_send")[0].client_id;
	expect(of("chat_queue").map((a) => a.op)).toEqual([
		{ do: "remove", client_id: "q1" },
		{ do: "move", client_id: id, to: 0 },
	]);
	await chat.send("three");
	expect(of("chat_queue")).toHaveLength(2);
});
