// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";

// A crew task as a turn of the shared chat: who says each fact (the task or its events), what an older server still
// shows, and what a message says of itself.
const { applyChunk, applyLine, emptyThread } = await import("#lib/chat/model.ts");
const { parseChunk, parseLine } = await import("#lib/chat/wire.ts");
const { viewTurn } = await import("#lib/chat/view.ts");
const { answeredText, createTurns } = await import("./turns.ts");

const task = (extra = {}) => ({
	id: "t1",
	ts: 1_700_000_000_000,
	source: "desktop",
	prompt: "fix the cart",
	state: "running",
	started_at: 1_700_000_000_000,
	...extra,
});
const ctx =
	(extra = {}) =>
	() => ({
		answered: () => undefined,
		stopping: false,
		full: false,
		setup: false,
		before: false,
		...extra,
	});
const eventsOf = (...events) => {
	let thread = emptyThread();
	events.forEach((event, i) => {
		thread = applyLine(thread, parseLine({ task_id: "t1", seq: i + 1, ts: 1_700_000_001, event })).thread;
	});
	return new Map([["t1", thread.turns[0]]]);
};
const viewOf = (t, runs = new Map(), c = ctx()) => {
	const [data] = createTurns()([t], runs, [], c);
	return viewTurn(data.turn, data.input);
};
const kinds = (v) => v.blocks.map((b) => b.kind);

describe("a server without run events", () => {
	test("its recorded steps are the calls, the last one running, none said to have worked", () => {
		const steps = [
			{ text: "Read /src/cart.ts", ts: 1_700_000_000_000 },
			{ text: "Bash bun test", ts: 1_700_000_002_000 },
		];
		const v = viewOf(task({ steps }));
		expect(v.live).toMatchObject({ kind: "call", call: { tool: "Bash", summary: "bun test" } });
		const done = viewOf(task({ steps, state: "done", result: "ok" }), new Map(), ctx());
		const calls = done.blocks.flatMap((b) => (b.kind === "fold" ? b.blocks : [b]));
		const statuses = calls.flatMap((b) => (b.calls ?? (b.call ? [b.call] : [])).map((c) => c.status));
		expect(statuses).toEqual(["unknown", "unknown"]);
	});

	test("a reply still reads under the message", () => {
		const v = viewOf(task({ state: "done", result: "It can merge." }));
		expect(v.blocks.find((b) => b.kind === "message").item.text).toBe("It can merge.");
	});
});

describe("the task owns where it stands", () => {
	test("the task's reply replaces what was heard while it was written", () => {
		let thread = emptyThread();
		const chunk = { task_id: "t1", message_id: "m1", offset: 0, text: "It can", after_seq: 0 };
		thread = applyChunk(thread, parseChunk(chunk)).thread;
		const runs = new Map([["t1", thread.turns[0]]]);
		expect(viewOf(task(), runs).blocks.find((b) => b.kind === "message").item.text).toBe("It can");
		const done = viewOf(task({ state: "done", result: "It can merge." }), runs);
		expect(done.blocks.filter((b) => b.kind === "message").map((b) => b.item.text)).toEqual([
			"It can merge.",
		]);
	});

	test("a task that stopped keeps the last words it wrote", () => {
		let thread = emptyThread();
		const chunk = { task_id: "t1", message_id: "m1", offset: 0, text: "Half of", after_seq: 0 };
		thread = applyChunk(thread, parseChunk(chunk)).thread;
		const v = viewOf(task({ state: "cancelled" }), new Map([["t1", thread.turns[0]]]));
		expect(v.blocks.find((b) => b.kind === "message").item.text).toBe("Half of");
		expect(v.live).toBeUndefined();
	});

	test("a failed task says why in one sentence, not twice with the sign-in card", () => {
		const failed = task({ state: "failed", error: "engine exited with 1" });
		expect(kinds(viewOf(failed))).toContain("error");
		expect(kinds(viewOf(failed, new Map(), ctx({ setup: true })))).not.toContain("error");
	});
});

describe("a call held for the person", () => {
	const held = { req: "r1", tool_name: "Bash", tool_input: {}, pane_key: "crew:c1:t1" };

	test("is a card even before the run events name it, and the live row says it needs you", () => {
		const v = viewOf(task(), new Map(), ctx({ held }));
		expect(v.blocks.find((b) => b.kind === "approval").item).toMatchObject({ id: "r1", tool: "Bash" });
		expect(v.live).toMatchObject({ kind: "needs", what: "approval" });
	});

	test("once answered (here or by someone else) nothing waits for it", () => {
		const runs = eventsOf(
			{ type: "phase", phase: "running" },
			{ type: "approval_held", req: "r1", tool: "Bash", expires_at: 1_700_000_900 },
			{ type: "phase", phase: "waiting", on: "call" },
		);
		const answered = () => ({ allow: true, scope: "once", at: 5 });
		const v = viewOf(task(), runs, ctx({ answered }));
		expect(v.blocks.find((b) => b.kind === "approval").item.decision).toBe("allow");
		expect(v.live.kind).not.toBe("needs");
	});

	test("the line says who answered, or what was granted", () => {
		expect(answeredText({ allow: true, scope: "once", at: 0, by: "Ana", device: "telegram" })).toBe(
			"Ana · Telegram",
		);
		expect(answeredText({ allow: true, scope: "task", at: 0 })).toBe("you, for this task");
		expect(answeredText({ allow: true, scope: "once", at: 0 })).toBeUndefined();
	});
});

describe("a summarized reply (review 20)", () => {
	const events = () =>
		eventsOf(
			{ type: "message", id: "m1", text: "Let me look.", truncated: false, last: false },
			{ type: "message", id: "m2", text: "The whole long answer, cut", truncated: true, last: true },
		);
	const said = (v) => v.blocks.filter((b) => b.kind === "message").map((b) => b.item.text);
	const done = task({
		state: "done",
		result: "Summary: it can merge.",
		reply_full: "Full.",
		summarized: true,
	});

	test("shows the summary in place of the final message, and the whole reply when asked", () => {
		expect(said(viewOf(done, events()))).toEqual(["Let me look.", "Summary: it can merge."]);
		expect(said(viewOf(done, events(), ctx({ full: true })))).toEqual(["Let me look.", "Full."]);
	});
});

describe("the agent's captures (review 2)", () => {
	test("two captures with the same bytes are one picture", () => {
		const shot = (name) => ({ name, mime: "image/png", bytes_len: 8, sha256: "same", source: "agent" });
		const [data] = createTurns()(
			[task({ state: "done", result: "ok", attachments: [shot("a.png"), shot("b.png")] })],
			new Map(),
			[],
			ctx(),
		);
		expect(data.turn.items.filter((i) => i.kind === "picture")).toHaveLength(1);
	});
});

describe("a slow or silent engine is named (#1543)", () => {
	test("starting until it is heard, and whose silence it is", () => {
		expect(viewOf(task(), new Map(), ctx({ engine: "omp" })).live).toMatchObject({ engine: "omp" });
		const runs = eventsOf({ type: "phase", phase: "running" }, { type: "stalled", secs: 300 });
		expect(viewOf(task(), runs, ctx({ engine: "omp" })).live).toMatchObject({
			kind: "silent",
			engine: "omp",
		});
	});
});

describe("a message says what is happening to it (#1543)", () => {
	const pending = { id: "p1", prompt: "go", state: "failed", error: "offline" };

	test("on its way, or not sent with the reason", () => {
		const [data] = createTurns()([], new Map(), [pending], ctx());
		expect(data.input.sent).toMatchObject({ text: "go", state: "failed", error: "offline" });
	});

	test("queued, and behind what when hostd says", () => {
		const t = task({ state: "queued", stage: { code: "previous_gate", since: 1_700_000_000, after: "t0" } });
		const v = viewOf(t);
		expect(v.blocks.find((b) => b.kind === "sent").sent.state).toBe("queued");
		expect(v.live).toMatchObject({ kind: "waiting", code: "previous_gate", after: "t0" });
	});

	test("an older hostd's reason for waiting is a stage, and one this build does not know is said as sent", () => {
		expect(viewOf(task({ state: "queued", waiting_for: "server busy" })).live).toMatchObject({
			kind: "waiting",
			code: "server_busy",
		});
		const v = viewOf(task({ state: "queued", waiting_for: "a full moon" }));
		expect(v.blocks.find((b) => b.kind === "sent").sent.error).toContain("a full moon");
	});

	test("a task that did not change keeps its turn, so the thread redraws only what moved", () => {
		const turns = createTurns();
		const t = task();
		const [first] = turns([t], new Map(), [], ctx());
		const [again] = turns([t], new Map(), [], ctx());
		expect(again).toBe(first);
		const [stopped] = turns([t], new Map(), [], ctx({ stopping: true }));
		expect(stopped).not.toBe(first);
	});
});
