// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The transcript's rules (atlas#1544, contract §3, T1-T10), each as a case, with the three weaknesses of Orca's chat
 * the contract names: words buried in a fold (stablyai/orca#43610), a fold that cannot be turned off (#23432) and
 * running chips that never clear (#64896).
 */
import { describe, expect, test } from "bun:test";
import { inLocale } from "../../../test/locale.ts";
import * as fx from "./fixtures.ts";
import { applyChunk, applyLine, emptyThread, type Thread } from "./model.ts";
import { viewTurn, type Block, type TurnInput, type ViewOptions } from "./view.ts";
import { parseChunk, parseLine } from "./wire.ts";
import { headerText, liveText, sentence } from "./words.ts";

type Ev = Record<string, unknown>;

function run(events: Ev[]): Thread {
	let thread = emptyThread();
	events.forEach((event, i) => {
		thread = applyLine(thread, parseLine({ task_id: "t1", seq: i + 1, ts: 1000 + i, event })!).thread;
	});
	return thread;
}

const view = (events: Ev[], input: Partial<TurnInput> = {}, opts: ViewOptions = {}) =>
	viewTurn(run(events).turns[0], { id: "t1", ...input }, opts);

const running = { type: "phase", phase: "running" };
const done = { type: "phase", phase: "done" };
const start = (id: string, tool: string, summary?: string, parent?: string) => ({
	type: "tool_started",
	call_id: id,
	tool,
	summary,
	parent,
});
const end = (id: string, tool: string, ok: boolean | null = true, extra: Ev = {}) => ({
	type: "tool_ended",
	call_id: id,
	tool,
	ok,
	...extra,
});
const call = (id: string, tool: string, summary: string, ok = true, extra: Ev = {}) => [
	start(id, tool, summary),
	end(id, tool, ok, extra),
];
const say = (id: string, text: string, last = false) => ({ type: "message", id, text, last });
const kinds = (blocks: Block[]) => blocks.map((b) => b.kind);

const WORK = [
	running,
	say("m0", "I'll look at the cart."),
	...call("a", "Read", "src/cart.ts"),
	...call("b", "Read", "src/total.ts"),
	...call("c", "Edit", "src/cart.ts", true, {
		files: [{ path: "src/cart.ts", op: "edited", added: 12, removed: 3 }],
	}),
];

describe("T1 header", () => {
	test("working, then worked for the time seen; none when the start was not seen", () => {
		expect(view(WORK).header).toEqual({ state: "working", since: 1_000_000 });
		const settled = view([...WORK, done]);
		expect(settled.header).toEqual({ state: "worked", ms: WORK.length * 1000 });
		expect(headerText(settled.header!, 0)).toBe("Worked for 8s");
		expect(view([done]).header).toEqual({ state: "worked" });
		expect(headerText({ state: "worked" }, 0)).toBe("Worked");
	});

	test("stopped and failed are said as such, and a clock behind the server never counts down", () => {
		expect(view([running, { type: "phase", phase: "cancelled" }]).header?.state).toBe("stopped");
		expect(view([running, { type: "phase", phase: "failed" }]).header?.state).toBe("failed");
		expect(headerText({ state: "working", since: 5000 }, 1000)).toBe("Working for 0s");
	});
});

describe("T2 one live row", () => {
	const live = (events: Ev[], input: Partial<TurnInput> = {}, opts: ViewOptions = {}) =>
		view(events, input, opts).live;

	test("priority: needs you > stopping > waiting > retrying > compacting > call > thinking > working", () => {
		const base = [running, { type: "reasoning", id: "r", done: false }];
		expect(live([running])?.kind).toBe("working");
		expect(live(base)?.kind).toBe("thinking");
		const calling = [...base, start("a", "Edit", "src/cart.ts")];
		expect(live(calling)?.kind).toBe("call");
		const compacting = [...calling, { type: "notice", code: "compaction", params: { state: "start" } }];
		expect(live(compacting)?.kind).toBe("compacting");
		const retrying = [
			...compacting,
			{ type: "retrying", why: "rate_limit", attempt: 1, max: 3, delay_ms: 9000 },
		];
		expect(live(retrying)?.kind).toBe("retrying");
		expect(live(retrying, { stage: { code: "server_busy" } })?.kind).toBe("waiting");
		expect(live(retrying, { stage: { code: "server_busy" }, stopping: true })?.kind).toBe("stopping");
		const held = [...retrying, { type: "approval_held", req: "q", tool: "Bash", expires_at: 9 }];
		expect(live(held, { stopping: true })?.kind).toBe("needs");
	});

	test("it names the subject", () => {
		expect(liveText(live([running, start("a", "Edit", "src/cart.ts")])!, 0)).toBe("Editing src/cart.ts");
		expect(liveText(live([running, start("a", "mcp__linear__get_issue")])!, 0)).toBe("Using get_issue");
	});

	test("compaction ends when the engine says so", () => {
		const events = [
			running,
			{ type: "notice", code: "compaction", params: { state: "start" } },
			{ type: "notice", code: "compaction", params: { state: "end" } },
		];
		expect(live(events)?.kind).toBe("working");
	});

	test("a question, a parked card and a delegated wait are told apart", () => {
		const wait = (on: string) => live([running, { type: "phase", phase: "waiting", on }]);
		expect(wait("question")).toMatchObject({ kind: "needs", what: "question" });
		expect(wait("card")).toMatchObject({ kind: "needs", what: "card" });
		expect(wait("child")).toMatchObject({ kind: "waiting", code: "child" });
	});

	test("never empty: queued with no reason, and a task with no event at all", () => {
		expect(liveText(live([{ type: "phase", phase: "queued" }])!, 0)).toBe("Queued");
		const bare = viewTurn(undefined, {
			id: "t2",
			phase: "queued",
			stage: { code: "a_code_of_a_newer_hostd" },
		});
		expect(liveText(bare.live!, 0)).toBe("Getting ready");
	});

	test("an offline server is not drawn as work; a settled turn has no live row", () => {
		expect(live(WORK, {}, { offline: true })?.kind).toBe("offline");
		expect(live([...WORK, done])).toBeUndefined();
	});

	test("text being written says so", () => {
		let thread = run([running]);
		thread = applyChunk(
			thread,
			parseChunk({ task_id: "t1", message_id: "m", offset: 0, text: "so", after_seq: 1 })!,
		).thread;
		expect(viewTurn(thread.turns[0], { id: "t1" }).live?.kind).toBe("writing");
	});
});

describe("what a picture showed wrong", () => {
	test("a turn whose helpers work is waiting for them, never silent", () => {
		const child = { type: "child", id: "k", kind: "subagent", name: "explorer", state: "running" };
		expect(view([running, child]).live).toMatchObject({ kind: "waiting", code: "child" });
		expect(view([running, { ...child, kind: "background" }]).live?.kind).toBe("working");
	});

	test("a held call says what it is for, from the call that waits", () => {
		const held = { type: "approval_held", req: "q", tool: "Bash", expires_at: 9 };
		const v = view([running, start("a", "Bash", "git push"), held]);
		expect(v.blocks).toMatchObject([{ kind: "approval", subject: "git push" }]);
	});
});

describe("T3-T5 work and words", () => {
	test("adjacent finished calls are one sentence, in order of first use, counting files", async () => {
		const blocks = view([...WORK, ...call("d", "Read", "src/cart.ts")]).blocks;
		expect(kinds(blocks)).toEqual(["message", "group"]);
		const group = blocks[1] as Extract<Block, { kind: "group" }>;
		expect(sentence(group.counts)).toBe("Read 2 files, edited 1 file");
		await inLocale("pt-BR", () => expect(sentence(group.counts)).toBe("Leu 2 arquivos, editou 1 arquivo"));
	});

	test("one call alone is itself; a running call is only in the live row", () => {
		const v = view([running, ...call("a", "Read", "x.ts"), start("b", "Bash", "bun test")]);
		expect(kinds(v.blocks)).toEqual(["call"]);
		expect(v.live).toMatchObject({ kind: "call", calls: [{ id: "b" }] });
	});

	test("a failed call is counted and stays visible", () => {
		const blocks = view([
			running,
			...call("a", "Read", "x.ts"),
			...call("b", "Bash", "bun test", false),
		]).blocks;
		const group = blocks[0] as Extract<Block, { kind: "group" }>;
		expect(group.failed.map((c) => c.id)).toEqual(["b"]);
		expect(sentence(group.counts)).toBe("Read 1 file, ran 1 command");
	});

	test("Orca weakness 1: words are never inside a group", () => {
		const v = view([running, ...call("a", "Read", "x"), say("m", "Found it."), ...call("b", "Read", "y")]);
		expect(kinds(v.blocks)).toEqual(["call", "message", "call"]);
	});

	test("a subagent's calls and words stay under its row, which says what it does now", () => {
		const v = view([
			running,
			{ type: "child", id: "k", kind: "subagent", name: "explorer", state: "running" },
			start("x", "Grep", "total", "k"),
		]);
		expect(kinds(v.blocks)).toEqual(["child"]);
		expect(v.blocks[0]).toMatchObject({ now: { id: "x" } });
		expect(v.live?.kind).toBe("waiting");
	});
});

describe("T6 the fold", () => {
	const settled = [
		...WORK,
		say("m1", "Now the tests."),
		...call("d", "Bash", "bun test"),
		say("m2", "Done: the coupon works.", true),
		done,
	];

	test("steps fold to one line right above the answer; every message stays outside", () => {
		const v = view(settled);
		expect(kinds(v.blocks)).toEqual(["message", "message", "fold", "message", "files"]);
		const fold = v.blocks[2] as Extract<Block, { kind: "fold" }>;
		expect(fold).toMatchObject({ steps: 4 });
		expect(v.blocks.at(-1)).toMatchObject({ kind: "files", total: { count: 1, added: 12, removed: 3 } });
		expect(kinds(fold.blocks)).toEqual(["group", "call"]);
		expect(v.blocks[3]).toMatchObject({ item: { id: "m2" } });
	});

	test("Orca weakness 2: with the setting, steps stay open where they happened", () => {
		const v = view(settled, {}, { keepOpen: true });
		expect(kinds(v.blocks)).toEqual(["message", "group", "message", "call", "message", "files"]);
	});

	test("failures, stops, questions, approvals, children and notices never fold", () => {
		const v = view([
			running,
			...call("a", "Read", "x"),
			...call("b", "Bash", "bun test", false),
			{ type: "approval_held", req: "q", tool: "Bash", expires_at: 9 },
			{ type: "approval_resolved", req: "q", decision: "allow", source: "person" },
			{ type: "child", id: "k", kind: "background", name: "server", state: "done" },
			{ type: "notice", code: "retry_fallback", params: { from: "a", to: "b" } },
			say("m", "ok", true),
			done,
		]);
		expect(kinds(v.blocks)).toEqual(["call", "approval", "child", "notice", "fold", "message"]);
		const failed = view([...WORK, { type: "phase", phase: "failed" }]);
		// What it changed before failing is on disk, so it is still listed.
		expect(kinds(failed.blocks)).toEqual(["message", "group", "files"]);
	});

	test("the answer falls back to the reply the place holds (a hostd without message events)", () => {
		const v = view([running, ...call("a", "Read", "x"), done], { reply: "Here it is." });
		expect(kinds(v.blocks)).toEqual(["fold", "message"]);
		expect(v.blocks[1]).toMatchObject({ item: { text: "Here it is.", last: true } });
		const texted = view([running, { type: "text", text: "From the event." }, done]);
		expect(texted.blocks).toMatchObject([{ item: { text: "From the event." } }]);
	});

	test("no duration when not seen; the fold still counts", () => {
		const v = view([...call("a", "Read", "x"), say("m", "ok", true), done]);
		expect(v.blocks[0]).toMatchObject({ kind: "fold", steps: 1, ms: undefined });
	});
});

describe("a cut turn (amendment 1, C)", () => {
	test("says so, keeps the unfinished call as unfinished, offers to go on, and nothing moves", () => {
		const v = view([running, ...call("a", "Read", "x"), start("b", "Bash", "bun test")], { cut: true });
		expect(v.header?.state).toBe("cut");
		expect(v.live).toBeUndefined();
		expect(kinds(v.blocks)).toEqual(["group", "cut"]);
		expect((v.blocks[0] as Extract<Block, { kind: "group" }>).calls.map((c) => c.status)).toEqual([
			"ok",
			"cut",
		]);
	});

	test("an engine that ran again is not cut", () => {
		const v = view([running, done], { cut: true });
		expect(v.header?.state).toBe("worked");
	});
});

describe("a folder not trusted yet (amendment 3)", () => {
	test("the message waits under a card that lists what would run, and only the card says it waits", () => {
		const trust = { folder: "/p/shop", runs: [{ kind: "hook", name: "PreToolUse", command: "./x.sh" }] };
		const v = viewTurn(undefined, {
			id: "t1",
			phase: "queued",
			sent: { text: "oi", state: "queued" },
			trust,
		});
		expect(kinds(v.blocks)).toEqual(["sent", "trust"]);
		expect(v.live).toBeUndefined();
	});

	test("a later message behind the same trust has no second card", () => {
		const trust = { folder: "/p/shop", runs: [] };
		const v = viewTurn(undefined, { id: "t1", sent: { text: "oi" }, trust, trustBelow: true });
		expect(kinds(v.blocks)).toEqual(["sent"]);
	});
});

describe("before the first word", () => {
	test("a first message with nothing ahead starts the engine, it is not queued", () => {
		for (const input of [
			{ stage: { code: "checking_engine" }, sent: { text: "oi", state: "queued" as const } },
			{ sent: { text: "oi", state: "sending" as const } },
		]) {
			const v = viewTurn(undefined, { id: "t1", phase: "queued", engine: "Claude Code", ...input });
			expect(v.live).toEqual({ kind: "starting", engine: "Claude Code" });
			expect(liveText(v.live!, 0)).toBe("Starting Claude Code");
			const bubble = v.blocks.find((b) => b.kind === "sent");
			expect(bubble?.kind === "sent" && bubble.sent.state).not.toBe("queued");
		}
	});
});

describe("T7-T10", () => {
	test("Orca weakness 3: what is running is what the events say is alive", () => {
		const child = (state: string) => ({ type: "child", id: "k", kind: "background", name: "server", state });
		expect(view([running, child("running")]).running.map((c) => c.id)).toEqual(["k"]);
		expect(view([running, child("running"), child("done")]).running).toEqual([]);
		// A sub-agent whose end was never said dies with its turn; background work keeps its row until its own end.
		const sub = { type: "child", id: "s", kind: "subagent", name: "explorer", state: "running" };
		expect(view([running, sub, child("running"), done]).running.map((c) => c.id)).toEqual(["k"]);
	});

	test("the plan is in the turn and summed up while it runs", () => {
		const plan = {
			type: "plan",
			items: [
				{ text: "Read the cart", status: "done" },
				{ text: "Create the coupon", status: "active" },
				{ text: "Test", status: "pending" },
			],
		};
		const v = view([running, plan]);
		expect(v.blocks[0]?.kind).toBe("plan");
		expect(v.plan).toEqual({ at: 2, total: 3, text: "Create the coupon" });
		expect(view([running, plan, done]).plan).toBeUndefined();
	});

	test("a question waits as a card and is then one line", () => {
		const ask = { question: "Which database?", options: [{ key: "pg", title: "PostgreSQL" }] };
		const open = view([running, { type: "phase", phase: "waiting", on: "question" }], { ask });
		expect(open.blocks).toMatchObject([{ kind: "question", ask }]);
		const answered = view([running, { type: "phase", phase: "waiting", on: "question" }, running], {
			ask: { ...ask, answer: { text: "PostgreSQL", by: "Rui", at: 1 } },
		});
		expect(answered.blocks).toMatchObject([{ kind: "question", ask: { answer: { by: "Rui" } } }]);
	});

	test("a turn's blocks have unique keys", () => {
		const v = view([...WORK, say("m1", "a"), ...call("d", "Bash", "x"), say("m2", "b", true), done]);
		const keys = v.blocks.map((b) => b.key);
		expect(new Set(keys).size).toBe(keys.length);
	});
});

// Each seen in the app on 2026-12-28 (app-notes-1).
describe("what the app showed wrong", () => {
	const cancelled = { type: "phase", phase: "cancelled" };
	const calls = (events: Ev[], input: Partial<TurnInput> = {}) =>
		view(events, input).blocks.flatMap((b) =>
			b.kind === "call" ? [b.call] : b.kind === "group" ? b.calls : [],
		);

	test("a call the person stopped is stopped, not failed; one that failed before is still failed", () => {
		const stopped = calls([running, start("z", "Bash", "sleep 30"), end("z", "Bash", false), cancelled]);
		expect(stopped.map((c) => c.status)).toEqual(["stopped"]);
		const cut = calls([running, start("z", "Bash", "sleep 30"), cancelled]);
		expect(cut.map((c) => c.status)).toEqual(["stopped"]);
		const before = calls([
			running,
			...call("a", "Bash", "bun test", false),
			say("m", "It failed."),
			cancelled,
		]);
		expect(before.map((c) => c.status)).toEqual(["failed"]);
	});

	test("a cut turn with nothing proving the message was read is one card, not two ways out", () => {
		const input = { cut: true, sent: { text: "go", state: "unknown" as const } };
		const { blocks } = view([running], input);
		expect(blocks.find((b) => b.kind === "cut")).toMatchObject({ unconfirmed: true });
		expect(blocks.find((b) => b.kind === "sent")).not.toHaveProperty("sent.state");
		const read = view([running, say("m", "Reading.")], input).blocks;
		expect(read.find((b) => b.kind === "cut")).not.toHaveProperty("unconfirmed");
	});

	test("an answered call says what was allowed", () => {
		const { blocks } = view([
			running,
			start("z", "Bash", "touch a && sleep 30"),
			{ type: "approval_held", req: "r1", tool: "Bash", expires_at: 0 },
			{ type: "approval_resolved", req: "r1", decision: "allow", source: "person" },
			end("z", "Bash"),
			done,
		]);
		expect(blocks.find((b) => b.kind === "approval")).toMatchObject({ subject: "touch a && sleep 30" });
	});

	test("under a second no time is said", () => {
		const at = (events: Ev[]) => {
			let thread = emptyThread();
			events.forEach((event, i) => {
				thread = applyLine(thread, parseLine({ task_id: "t1", seq: i + 1, ts: 1000, event })!).thread;
			});
			return viewTurn(thread.turns[0], { id: "t1" });
		};
		const folded = at([running, ...call("a", "Read", "a.ts"), say("m", "done", true), done]);
		expect(folded.blocks.find((b) => b.kind === "fold")).toHaveProperty("ms", undefined);
		expect(at([running, say("m", "hi", true), done]).header).toBeUndefined();
	});
});

test("who answered is you on this computer, the device elsewhere, a name only for another person", async () => {
	const { answererName } = await import("./words.ts");
	expect(["desktop", "phone:abc", "Ana", undefined].map(answererName)).toEqual([
		"you",
		"you on your phone",
		"Ana",
		undefined,
	]);
	const { blocks } = view([
		{ type: "approval_held", req: "r1", tool: "Bash", expires_at: 0 },
		{ type: "approval_resolved", req: "r1", decision: "allow", source: "person", by: "phone:abc" },
	]);
	expect(blocks.find((b) => b.kind === "approval")).toMatchObject({ item: { by: "phone:abc" } });
});

test("a denied call is its receipt alone, and only that call's row goes", () => {
	const call = (id, ok) => [
		{ type: "tool_started", call_id: id, tool: "Bash", summary: id },
		{ type: "tool_ended", call_id: id, tool: "Bash", ok },
	];
	const events = [
		{ type: "phase", phase: "running" },
		{ type: "tool_started", call_id: "push", tool: "Bash", summary: "git push" },
		{ type: "tool_started", call_id: "test", tool: "Bash", summary: "bun test" },
		{ type: "approval_held", req: "r", tool: "Bash", ask: { id: "r", call_id: "push" } },
		{ type: "approval_resolved", req: "r", decision: "deny", source: "person" },
		{ type: "tool_ended", call_id: "push", tool: "Bash", ok: false },
		{ type: "tool_ended", call_id: "test", tool: "Bash", ok: false },
	];
	let thread = emptyThread();
	events.forEach((event, i) => {
		thread = applyLine(thread, parseLine({ turn: "t", seq: i + 1, ts: 100 + i, event })).thread;
	});
	const { blocks } = viewTurn(thread.turns[0], { id: "t" });
	expect(blocks.flatMap((b) => (b.kind === "call" ? [b.call.callId] : b.kind))).toEqual(["test", "approval"]);
	expect(blocks[1].subject).toBe("git push");
});

// Seen in the app on 2026-12-28: a question left open by Stop stood there with no word of what became of it.
test("a question the person stopped at says it was not answered; one still open does not", () => {
	const input = {
		id: "t1",
		sent: { text: "x" },
		questions: [{ question: "Which?", options: [{ key: "a", title: "A" }] }],
	};
	const asked = [fx.running, fx.waiting("question")];
	const at = (events) => {
		const [t] = fx.turns({ input, events });
		return viewTurn(t.turn, t.input).blocks.find((b) => b.kind === "question");
	};
	expect(at([...asked, fx.cancelled])).toMatchObject({ open: false, unanswered: true });
	expect(at(asked)).toMatchObject({ open: true });
	expect(at(asked).unanswered).toBeUndefined();
});
