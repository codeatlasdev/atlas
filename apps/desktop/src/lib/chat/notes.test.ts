// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** What the chat must not say untruly (review of the gallery pictures, atlas#1544). */
import { describe, expect, test } from "bun:test";
import { inLocale } from "../../../test/locale.ts";
import { applyLine, emptyThread } from "./model.ts";
import { viewTurn } from "./view.ts";
import { parseLine } from "./wire.ts";
import { effortName, liveText, quietText } from "./words.ts";

function run(events) {
	let thread = emptyThread();
	events.forEach((event, i) => {
		thread = applyLine(thread, parseLine({ task_id: "t1", seq: i + 1, ts: 1000 + i, event })).thread;
	});
	return thread.turns[0];
}
const running = { type: "phase", phase: "running" };
const call = { type: "tool_started", call_id: "a", tool: "Read", summary: "x" };
const child = (id, state, kind = "subagent") => ({ type: "child", id, name: id, kind, state });
const sent = (v) => v.blocks.find((b) => b.kind === "sent").sent;

describe("truth", () => {
	test("a long wait says who is silent and for how long", () => {
		const working = viewTurn(
			run([running, call, { type: "tool_ended", call_id: "a", tool: "Read", ok: true }]),
			{
				id: "t1",
				engine: "omp",
			},
		).live;
		expect(quietText(working, 40_000)).toBe("No word from omp for 40s");
		expect(quietText(viewTurn(run([running]), { id: "t1" }).live, 40_000)).toBe("Quiet for 40s");
	});

	test("the live row names the engine while it starts and when it says nothing", () => {
		const input = { id: "t1", engine: "omp" };
		expect(liveText(viewTurn(run([running]), input).live, 0)).toBe("Starting omp");
		expect(liveText(viewTurn(run([running, call]), input).live, 0)).toBe("Reading x");
		const silent = viewTurn(run([running, { type: "stalled", secs: 300 }]), input).live;
		expect(liveText(silent, 0)).toBe("No word from omp");
		expect(liveText(viewTurn(run([running]), { id: "t1" }).live, 0)).toBe("Working");
	});

	test("a turn that answered or called proves its message was read: no Retry that would send it twice", () => {
		for (const state of ["unknown", "sending", "queued", "failed"]) {
			const v = viewTurn(run([running, call]), { id: "t1", sent: { text: "hi", state }, cut: true });
			expect(sent(v).state).toBe("read");
		}
		const silent = viewTurn(run([running]), { id: "t1", sent: { text: "hi", state: "unknown" }, cut: true });
		// Nothing proves it: the card under the turn says so, and offers to send it again.
		expect(silent.blocks.find((b) => b.kind === "cut")).toMatchObject({ unconfirmed: true });
	});

	test("a message behind a folder not trusted says so, not that it is queued", () => {
		const v = viewTurn(undefined, {
			id: "t1",
			phase: "queued",
			sent: { text: "hi", state: "queued" },
			trust: { folder: "/p", runs: [] },
		});
		expect(sent(v).state).toBe("waiting_trust");
	});

	test("waiting names who is being waited for, the one who failed left out", () => {
		const v = viewTurn(
			run([running, child("explorer", "running"), child("Lia", "waiting"), child("tests", "failed")]),
			{
				id: "t1",
			},
		);
		expect(liveText(v.live, 0)).toBe("Waiting for explorer and Lia");
	});

	test("a known effort level gets our word, an unknown one keeps its own name", async () => {
		await inLocale("pt-BR", () => {
			expect(effortName({ id: "medium", name: "Medium" })).toBe("Médio");
			expect(effortName({ id: "ultra", name: "Ultra" })).toBe("Ultra");
		});
	});

	test("the rule an approval would allow for the session is the engine's own, when it offers one", () => {
		const held = {
			type: "approval_held",
			req: "q",
			tool: "Bash",
			expires_at: 9,
			ask: { id: "q", always: true, rules: ["Bash(git push:*)"] },
		};
		const v = viewTurn(run([running, held]), { id: "t1" });
		expect(v.blocks[0]).toMatchObject({ item: { rule: "Bash(git push:*)" } });
	});
});
