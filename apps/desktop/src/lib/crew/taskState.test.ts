// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import words from "../../../../../testdata/crew/crew_task_words.json" with { type: "json" };
import { inLocale } from "../../../test/locale.ts";

// atlas#1543: a message that was sent never says nothing, and the thread, the header, the sidebar and the board say it
// with the same words. The states and reasons walked here are the ones hostd writes (`crew_task_words.json`).
// The modules are imported after the DOM setup above has run, as in turns.test.ts.
const { viewTurn } = await import("#lib/chat/view.ts");
const { liveText } = await import("#lib/chat/words.ts");
const { inputOf, turnOf } = await import("./chat/turns.ts");
const { behindOf, heldLine } = await import("./taskState.ts");

const SENT = 1_700_000_000_000;
const ctx = { answered: () => undefined, stopping: false, full: false, setup: false, before: false };
const task = (extra = {}) => ({
	id: "t1",
	ts: SENT,
	source: "desktop",
	prompt: "go",
	state: "queued",
	...extra,
});
const viewOf = (t) => viewTurn(turnOf(t, undefined, ctx), inputOf(t, ctx));
const thread = (t) => liveText(viewOf(t).live, SENT);

/** The line in each language; fails on an empty one and on English left in pt-BR. */
async function inBoth(name: string, line: () => string): Promise<string> {
	let en = "";
	await inLocale("en", () => {
		en = line();
	});
	await inLocale("pt-BR", () => {
		const pt = line();
		expect(pt?.trim(), name).toBeTruthy();
		expect(pt, name).not.toBe(en);
	});
	expect(en.trim(), name).toBeTruthy();
	return en;
}

describe("every step and reason hostd can send", () => {
	test("each step has words of its own, the same in the thread and on the board", async () => {
		const lines = new Set<string>();
		for (const code of words.stage_codes) {
			const t = task({ stage: { code, since: SENT / 1000 } });
			const said = await inBoth(code, () => thread(t));
			await inLocale("en", () => expect(heldLine(t, SENT), code).toBe(said));
			await inBoth(code, () => heldLine(t, SENT));
			lines.add(said);
		}
		// A code this app has no words for reads as the generic line, which this counts out.
		await inLocale("en", () => lines.add(thread(task({ stage: { code: "a_newer_one", since: 1 } }))));
		expect(lines.size).toBe(words.stage_codes.length + 1);
	});

	test("each reason an older hostd sends is worded the same in both places, never as its own English", async () => {
		for (const reason of Object.values(words.waiting_for)) {
			const t = task({ waiting_for: reason });
			const said = await inBoth(reason, () => thread(t));
			await inLocale("en", () => expect(heldLine(t, SENT)).toBe(said));
			await inBoth(reason, () => heldLine(t, SENT));
			expect(said).not.toContain(reason);
		}
	});

	test("a step this build does not know still reads, with the reason it does know first", async () => {
		const unknown = { code: "a_newer_one", since: SENT / 1000 };
		await inBoth("unknown step", () => heldLine(task({ stage: unknown }), SENT));
		const busy = task({ stage: unknown, waiting_for: words.waiting_for.server_busy });
		await inLocale("en", () => {
			expect(heldLine(busy, SENT)).toBe(thread(task({ waiting_for: words.waiting_for.server_busy })));
			expect(thread(busy)).toBe(heldLine(busy, SENT));
		});
	});

	test("the thread says since when for a task with no step of its own", () => {
		for (const extra of [{}, { waiting_for: words.waiting_for.server_busy }, { preparing: "node 24" }])
			expect(viewOf(task(extra)).live, JSON.stringify(extra)).toMatchObject({ since: SENT });
	});

	test("the board says since when once a step is long", async () => {
		const t = task({ stage: { code: "cleaning_previous", since: SENT / 1000 } });
		await inLocale("en", () => {
			expect(heldLine(t, SENT + 3_000)).toBe("Finishing the previous task");
			expect(heldLine(t, SENT + 80_000)).toBe("Finishing the previous task · 1m 20s");
			// A plain queue says nothing there: the column is Queued.
			expect(heldLine(task(), SENT + 80_000)).toBe("");
		});
	});
});

describe("every task state", () => {
	test("each one shows the person something in their language", async () => {
		for (const state of [...words.task_states, "a_newer_state"].map((s) =>
			s === "a_newer_state" ? "unknown" : s,
		)) {
			const t = task({ state });
			const v = viewOf(t);
			if (state === "queued" || state === "running" || state === "waiting_action")
				await inBoth(state, () => liveText(viewOf(t).live, SENT));
			else if (state === "done")
				await inBoth(state, () => viewOf(t).blocks.find((b) => b.kind === "message").item.text);
			else if (state === "failed")
				await inBoth(state, () => viewOf(t).blocks.find((b) => b.kind === "error").error.title);
			// Stopped is said by the turn's header; a state from a newer hostd by the line under the turn (TurnAfter).
			else if (state === "cancelled") expect(v.header?.state).toBe("stopped");
			else expect(state).toBe("unknown");
		}
	});

	test("an engine's own text is never the main sentence, and stays as the detail", () => {
		const raw = "thread 'main' panicked at src/x.rs:1";
		for (const error_code of [undefined, "crew.engine.provider_error"]) {
			const { error } = inputOf(task({ state: "failed", error: raw, error_code }), ctx);
			expect(error.title).not.toContain(raw);
			expect(error.detail).toBe(raw);
		}
		// hostd's own endings are worded by the app: they are the sentence, with nothing behind them.
		const stopped = inputOf(
			task({ state: "failed", error: "stopped", error_code: "crew.budget.stopped" }),
			ctx,
		);
		expect(stopped.error).toEqual({ title: "Stopped from its budget card." });
	});
});

describe("behindOf", () => {
	const running = task({ id: "t0", state: "running", prompt: "first" });
	test("a queued task names the one hostd says it waits for, else the only one running", () => {
		const held = task({ stage: { code: "previous_gate", since: 1, after: "t9" } });
		const before = task({ id: "t9", state: "done", prompt: "old" });
		expect(behindOf(held, [before, running, held])).toBe(before);
		expect(behindOf(task(), [running, task()])).toBe(running);
	});
	test("nothing is named when it cannot be told which, or the task is not waiting", () => {
		const other = { ...running, id: "t2" };
		expect(behindOf(task(), [running, other, task()])).toBeUndefined();
		expect(behindOf(task(), [task()])).toBeUndefined();
		expect(behindOf(task({ state: "running" }), [running])).toBeUndefined();
		// Held by the server, not by a task of this crewmate.
		expect(behindOf(task({ waiting_for: words.waiting_for.server_busy }), [running])).toBeUndefined();
	});
});
