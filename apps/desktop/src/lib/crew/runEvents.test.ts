// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: Atlas Desktop reads the typed run events (`crew_run`), the `crew_run_since` reply and the attention list
// (`crew_attention`, N2 #696) exactly as hostd's own serializer writes them. The fixtures are produced by Rust
// (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::run_events), never by hand: the phone reads the same files.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
	applyRun,
	applySince,
	hasRunEvents,
	parseRunLine,
	pendingApprovals,
	RUN_EVENTS_CAP,
	toolRows,
} from "./runEvents.ts";
import { ageMs, parseAttention, parseAttentionPush } from "./attention.ts";

const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../testdata/crew", name), "utf8"));
const headless = fixture("crew_run_headless.json");
const terminal = fixture("crew_run_terminal.json");
const approval = fixture("crew_run_approval.json");
// A claude task that keeps a todo list: three `TodoWrite` calls, the third a repeat of the second (no event for it).
const planned = fixture("crew_run_plan.json");
// What hostd pushes after a restart that found the task's events file full (#984): numbers below what clients hold, `gen` set.
const restarted = fixture("crew_run_generation.json");

/** Every line of `lines` applied in order to a fresh task. */
function run(lines) {
	let state;
	const gaps = [];
	for (const raw of lines) {
		const line = parseRunLine(raw);
		const out = applyRun(state, line);
		state = out.state;
		gaps.push(out.gap);
	}
	return { state, gaps };
}

describe("the capability", () => {
	test("is read from info.caps, and only as a list entry", () => {
		expect(RUN_EVENTS_CAP).toBe("crew_run_events");
		expect(hasRunEvents(["pty_attach_raw", "crew_run_events"])).toBe(true);
		expect(hasRunEvents(["pty_attach_raw"])).toBe(false);
		expect(hasRunEvents(undefined)).toBe(false);
		expect(hasRunEvents("crew_run_events")).toBe(false);
	});
});

describe("a headless claude task's events", () => {
	test("every line of the real fixture parses, with the clock in milliseconds", () => {
		for (const raw of [...headless, ...terminal, ...approval]) {
			const line = parseRunLine(raw);
			expect(line).not.toBeNull();
			expect(line.ts).toBe(raw.ts * 1000);
			expect(line.seq).toBe(raw.seq);
		}
	});

	test("become one row per call, paired by the engine's id, with the status hostd reported", () => {
		const { state, gaps } = run(headless);
		expect(gaps.every((g) => g === false)).toBe(true);
		expect(toolRows(state).map((r) => [r.callId, r.tool, r.summary, r.status, r.durationMs])).toEqual([
			["toolu_015XxziyuBCXkka8QToWCA9m", "Bash", "ls missing-dir", "failed", 1250],
			["toolu_01KZwecLS2W3ZcDgGxgXkJzE", "Bash", "ls -1", "ok", 1250],
		]);
		expect(state.phase).toBe("done");
		expect(state.text).toContain("a.txt");
		expect(state.seq).toBe(headless.at(-1).seq);
	});

	test("a call that started and did not end is running, and ends in place when its end arrives", () => {
		const open = headless.slice(0, 2); // running, tool_started
		const { state } = run(open);
		expect(toolRows(state).map((r) => [r.status, r.durationMs])).toEqual([["running", undefined]]);
		const ended = applyRun(state, parseRunLine(headless[2])).state;
		expect(toolRows(ended)).toHaveLength(1);
		expect(toolRows(ended)[0].status).toBe("failed");
	});
});

describe("a terminal agent's events", () => {
	test("read the same: a hook that does not say how a call ended is not a failure, one that says it failed is", () => {
		const { state } = run(terminal);
		expect(toolRows(state).map((r) => [r.callId, r.summary, r.status])).toEqual([
			["toolu_t1", "cargo test -p atlas-host", "ok"],
			["toolu_t2", "src/lib.rs", "failed"],
		]);
		expect(state.phase).toBe("done");
	});
});

describe("held calls", () => {
	test("wait as an entry without a decision, and keep who decided what once answered", () => {
		const firstHeld = approval.findIndex((l) => l.event.type === "approval_held");
		const held = run(approval.slice(0, firstHeld + 1)).state;
		expect(pendingApprovals(held).map((a) => [a.req, a.tool])).toEqual([["req-1", "Bash"]]);
		const all = run(approval).state;
		expect(pendingApprovals(all)).toEqual([]);
		// Allowed then denied, each by the person, in the order they were held.
		expect(all.approvals.map((a) => [a.req, a.tool, a.decision, a.source])).toEqual([
			["req-1", "Bash", "allow", "person"],
			["req-2", "Bash", "deny", "person"],
		]);
		expect(all.approvals[0].seq).toBeLessThan(all.approvals[1].seq);
	});

	test("an answer whose hold was not seen is still an entry (a client that opened in between)", () => {
		const answerOnly = approval.filter((l) => l.event.type === "approval_resolved")[0];
		const seeded = applyRun(
			{ seq: answerOnly.seq - 1, gen: 0, rows: [], approvals: [] },
			parseRunLine(answerOnly),
		).state;
		expect(seeded.approvals.map((a) => [a.req, a.tool, a.decision])).toEqual([["req-1", "", "allow"]]);
	});
});

describe("what a waiting task waits on", () => {
	const question = fixture("crew_run_question.json");

	test("is kept from hostd's `on`, and dropped when the task runs again", () => {
		const waiting = run(question.slice(0, 2)).state;
		expect(waiting.phase).toBe("waiting");
		expect(waiting.waitingOn).toBe("question");
		expect(waiting.askSeq).toBe(2);
		const again = run(question).state;
		expect(again.phase).toBe("running");
		expect(again.waitingOn).toBeUndefined();
	});

	test("a phase of a newer hostd with an `on` this build does not know leaves it unset", () => {
		const line = { ...question[1], event: { ...question[1].event, on: "something-new" } };
		expect(run([question[0], line]).state.waitingOn).toBeUndefined();
	});
});

describe("a tool row's place", () => {
	test("is the number of the event that opened it", () => {
		const { state } = run(terminal);
		expect(toolRows(state).map((r) => r.seq)).toEqual([2, 4]);
	});
});

describe("a missed event", () => {
	test("a number that skips is a gap: the state keeps what it has and says to read crew_run_since", () => {
		const first = parseRunLine(headless[0]);
		const skipped = parseRunLine(headless[3]);
		const out = applyRun(applyRun(undefined, first).state, skipped);
		expect(out.gap).toBe(true);
		expect(out.state.seq).toBe(1);
		expect(toolRows(out.state)).toHaveLength(0);
	});

	test("the first event of a task seen from the middle is a gap too (the client opened while it ran)", () => {
		expect(applyRun(undefined, parseRunLine(headless[2])).gap).toBe(true);
	});

	test("an event already applied changes nothing", () => {
		const { state } = run(headless.slice(0, 3));
		const again = applyRun(state, parseRunLine(headless[2]));
		expect(again.gap).toBe(false);
		expect(again.state).toBe(state);
	});

	test("the since reply fills the gap: the rest applied in order, the sequence caught up", () => {
		const since = fixture("crew_run_since.json");
		expect(since.events.map((e) => e.seq)).toEqual([1, 2]);
		let state = applySince(undefined, since);
		expect(state.seq).toBe(2);
		// The remaining events of the same run arrive as pushes, and are not a gap.
		for (const raw of terminal.slice(2)) {
			const out = applyRun(state, parseRunLine(raw));
			expect(out.gap).toBe(false);
			state = out.state;
		}
		expect(toolRows(state)).toHaveLength(2);
		expect(state.phase).toBe("done");
	});

	test("a since reply that was cut short says so", () => {
		const since = fixture("crew_run_since.json");
		expect(since.more).toBe(true);
		expect(applySince(undefined, since).more).toBe(true);
	});
});

describe("what a newer hostd may send", () => {
	test("an event type this build does not know still advances the sequence and shows nothing", () => {
		const line = parseRunLine({ ...headless[0], seq: 1, event: { type: "plan_updated", steps: [] } });
		expect(line.event.type).toBe("unknown");
		const out = applyRun(undefined, line);
		expect(out.gap).toBe(false);
		expect(out.state.seq).toBe(1);
		expect(toolRows(out.state)).toEqual([]);
	});

	test("a phase it does not know is kept as unknown, never thrown", () => {
		const out = applyRun(
			undefined,
			parseRunLine({ ...headless[0], event: { type: "phase", phase: "reviewing" } }),
		);
		expect(out.state.phase).toBe("unknown");
	});

	test("a line with no sequence or no task is not an event", () => {
		expect(parseRunLine({ ev: "crew_run", task_id: "t", event: { type: "phase" } })).toBeNull();
		expect(parseRunLine({ ev: "crew_run", seq: 1, event: {} })).toBeNull();
		expect(parseRunLine(null)).toBeNull();
	});
});

describe("the attention list", () => {
	const cards = fixture("crew_attention_cards.json");
	const mixed = fixture("crew_attention_mixed.json");
	const failed = fixture("crew_attention_failed.json");

	test("keeps hostd's order (oldest first) and reads every kind of card", () => {
		const list = parseAttention(mixed);
		expect(list.map((e) => [e.kind, e.crewmateName])).toEqual([
			["approval", "Pat"],
			["card", "Gerente"],
		]);
		const all = parseAttention(cards);
		expect(all).toHaveLength(13);
		expect(new Set(all.map((e) => e.actionKind))).toEqual(
			new Set([
				"connect_github",
				"provide_secret",
				"input",
				"choose",
				"sign_in_engine",
				"add_trigger",
				"refused",
				"prove_ui",
				"uncertain_call",
				"unattended_engine",
				"dropped",
				"delegation",
				"budget",
			]),
		);
		expect(all.find((e) => e.actionKind === "budget").kind).toBe("budget");
	});

	test("an entry says what answering means: the command and what it takes", () => {
		const [approvalEntry, card] = parseAttention(mixed);
		expect(approvalEntry.answer).toEqual({ via: "agent_approve", req: "req-1", values: ["allow", "deny"] });
		expect(approvalEntry.tool).toBe("Bash");
		expect(card.answer).toEqual({ via: "crewmate_action_answer", values: ["A", "B"] });
		expect(parseAttention(failed)[0].answer).toEqual({ via: "crewmate_task" });
	});

	test("an age counts on from the moment it was read", () => {
		const [first] = parseAttention(mixed);
		expect(first.ageS).toBe(42);
		expect(ageMs(first, 10_000, 10_000)).toBe(42_000);
		expect(ageMs(first, 10_000, 13_500)).toBe(45_500);
	});

	test("a kind this build does not know is `unknown`, kept, never dropped", () => {
		const list = parseAttention({ entries: [{ ...mixed.entries[0], kind: "escalation" }] });
		expect(list).toHaveLength(1);
		expect(list[0].kind).toBe("unknown");
	});

	test("a reply that is not a list is an error, not an empty list", () => {
		expect(parseAttention(undefined)).toBeNull();
		expect(parseAttention({ entries: "x" })).toBeNull();
		expect(parseAttention({ entries: [] })).toEqual([]);
	});

	test("the push carries the count the list will have", () => {
		expect(parseAttentionPush(fixture("crew_attention_event.json"))).toBe(3);
		expect(parseAttentionPush({ ev: "crew_paused", paused: true })).toBeNull();
	});
});

describe("the numbering that started over (#984)", () => {
	const held = (extra = {}) => ({ seq: 300, gen: 0, rows: [], approvals: [], phase: "running", ...extra });

	test("the fixture is hostd's: a run with a gen and numbers below the 300 a client holds", () => {
		expect(restarted.map((e) => e.seq)).toEqual([101, 102, 103]);
		expect(restarted.every((e) => e.gen === 1_700_000_000_000)).toBe(true);
	});

	test("a client that held seq 300 follows the new run instead of ignoring it for ever", () => {
		let state = held({ rows: [{ callId: "old", tool: "Bash", status: "running", startedAt: 1 }] });
		for (const raw of restarted) {
			const out = applyRun(state, parseRunLine(raw));
			expect(out.gap).toBe(false);
			state = out.state;
		}
		expect(state.seq).toBe(103);
		expect(state.gen).toBe(1_700_000_000_000);
		expect(state.phase).toBe("running");
		// The call that may have ended in the lost stretch does not stay "running".
		expect(toolRows(state)).toHaveLength(0);
	});

	test("the same generation again, or an older one, changes nothing", () => {
		const first = applyRun(held(), parseRunLine(restarted[0])).state;
		expect(applyRun(first, parseRunLine(restarted[0])).state).toBe(first);
		expect(applyRun(first, parseRunLine({ ...restarted[0], gen: undefined, seq: 50 })).state).toBe(first);
	});

	test("a client that was behind the restart reads the stored events first and follows on, without losing them", () => {
		const since = fixture("crew_run_since.json");
		const state = applySince(undefined, since); // seq 2, gen 0
		const next = applyRun(state, { ...parseRunLine(restarted[0]), seq: 3 });
		expect(next.gap).toBe(false);
		expect(next.state.gen).toBe(1_700_000_000_000);
		expect(next.state.seq).toBe(3);
		expect(toolRows(next.state)).toHaveLength(1);
	});
});

describe("the agent's plan", () => {
	test("the latest snapshot of the real hostd stream is the whole checklist, in the three statuses", () => {
		const { state, gaps } = run(planned);
		expect(gaps.every((g) => g === false)).toBe(true);
		expect(state.plan.map((i) => i.status)).toEqual(["done", "active", "pending"]);
		expect(state.plan[0].text).toBe("Read the code");
		expect(state.plan[2].text).toBe("Run the tests");
		// Its tool calls are still rows: the plan is one more thing hostd says of them, not a replacement.
		expect(toolRows(state).map((r) => r.tool)).toEqual(["TodoWrite", "TodoWrite", "TodoWrite"]);
	});

	test("an earlier snapshot is replaced, never merged, and the one before the last shows the list as it was", () => {
		const plans = planned.filter((l) => l.event.type === "plan");
		expect(plans).toHaveLength(2);
		const upTo = (n) => run(planned.slice(0, planned.indexOf(plans[n]) + 1)).state;
		expect(upTo(0).plan.map((i) => i.status)).toEqual(["active", "pending", "pending"]);
		expect(upTo(1).plan.map((i) => i.status)).toEqual(["done", "active", "pending"]);
	});

	test("a cleared plan leaves an empty list, a task with none has no plan, and a malformed item is skipped", () => {
		const line = (items) => ({
			crewmate_id: "c",
			task_id: "t",
			seq: 1,
			ts: 1,
			event: { type: "plan", items },
		});
		expect(run([planned[0]]).state.plan).toBeUndefined();
		const cleared = applyRun(undefined, parseRunLine(line([]))).state;
		expect(cleared.plan).toEqual([]);
		const odd = parseRunLine(
			line([
				{ text: "ok", status: "active" },
				{ status: "done" },
				{ text: "  ", status: "done" },
				{ text: "x", status: "weird" },
			]),
		);
		expect(odd.event.items).toEqual([
			{ text: "ok", status: "active" },
			{ text: "x", status: "pending" },
		]);
	});
});

describe("the engine's silence (`stalled`)", () => {
	// The line hostd's watchdog wrote (`crew::tests::engine_signin_gate`).
	const stalled = fixture("crew_run_stalled.json")[0];
	const at = (seq, event) => ({ ...stalled, seq, event });

	test("hostd's own line is read, and kept while it lasts", () => {
		const s = applyRun(undefined, parseRunLine({ ...stalled, seq: 1 })).state;
		expect(s.stalledSecs).toBe(130);
	});

	test("is gone with the next thing the task does, whichever it is", () => {
		const s = applyRun(undefined, parseRunLine({ ...stalled, seq: 1 })).state;
		for (const event of [
			{ type: "tool_started", call_id: "c1", tool: "Bash", summary: null },
			{ type: "phase", phase: "running" },
			{ type: "text", text: "hi" },
		]) {
			const next = applyRun(s, parseRunLine(at(2, event))).state;
			expect(next.stalledSecs, event.type).toBeUndefined();
		}
	});

	test("a line this build does not know is not a sign of life", () => {
		let s = applyRun(undefined, parseRunLine({ ...stalled, seq: 1 })).state;
		s = applyRun(s, parseRunLine(at(2, { type: "from_the_future" }))).state;
		expect(s.stalledSecs).toBe(130);
	});
});

describe("a provider refusal the engine waits out (`retrying`)", () => {
	// The lines hostd pushed for a Claude turn rate limited twice (`crew::tests::engine_sessions`).
	const lines = fixture("crew_run_retrying.json");
	const at = (seq, event) => ({ ...lines[0], seq, event });

	test("hostd's own line is read with its countdown's start, and the latest attempt wins", () => {
		let s = applyRun(undefined, parseRunLine({ ...lines[0], seq: 1 })).state;
		expect(s.retry).toEqual({
			why: lines[0].event.why,
			attempt: lines[0].event.attempt,
			max: lines[0].event.max,
			delayMs: lines[0].event.delay_ms,
			at: lines[0].ts * 1000,
		});
		s = applyRun(s, parseRunLine({ ...lines[1], seq: 2 })).state;
		expect(s.retry?.attempt).toBe(lines[1].event.attempt);
	});

	test("a plan limit's reset is read in milliseconds", () => {
		const event = {
			type: "retrying",
			why: "usage_limit",
			attempt: 1,
			max: 10,
			delay_ms: 0,
			resets_at: 1_800_000_000,
		};
		expect(applyRun(undefined, parseRunLine(at(1, event))).state.retry?.resetsAt).toBe(1_800_000_000_000);
	});

	test("is gone with the next thing the task does, but not with a silence while it waits", () => {
		const s = applyRun(undefined, parseRunLine({ ...lines[0], seq: 1 })).state;
		const quiet = applyRun(s, parseRunLine(at(2, { type: "stalled", secs: 130 }))).state;
		expect(quiet.retry).toBeDefined();
		for (const event of [
			{ type: "tool_started", call_id: "c1", tool: "Bash", summary: null },
			{ type: "text", text: "hi" },
			{ type: "phase", phase: "failed" },
		]) {
			expect(applyRun(s, parseRunLine(at(2, event))).state.retry, event.type).toBeUndefined();
		}
	});
});
