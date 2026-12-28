/**
 * Conversations for the gallery and the bench, written as hostd's lines and read through the real parser and fold, so
 * what is drawn is what these events would draw.
 */
import { applyChunk, applyLine, emptyThread, type Thread } from "./model.ts";
import type { TurnData } from "./rows.ts";
import type { TurnInput } from "./view.ts";
import { parseChunk, parseLine } from "./wire.ts";

export type Ev = Record<string, unknown>;

/** Seconds: every fixture's clock starts here, `ago` seconds before `now`. */
export const startOf = (ago: number) => Math.floor(Date.now() / 1000) - ago;

export const running: Ev = { type: "phase", phase: "running" };
export const done: Ev = { type: "phase", phase: "done" };
export const failed: Ev = { type: "phase", phase: "failed" };
export const cancelled: Ev = { type: "phase", phase: "cancelled" };
export const waiting = (on: string): Ev => ({ type: "phase", phase: "waiting", on });
export const say = (id: string, text: string, last = false): Ev => ({ type: "message", id, text, last });
export const start = (id: string, tool: string, summary: string, parent?: string): Ev => ({
	type: "tool_started",
	call_id: id,
	tool,
	summary,
	parent,
});
export const call = (id: string, tool: string, summary: string, ok = true, extra: Ev = {}): Ev[] => [
	start(id, tool, summary),
	{ type: "tool_ended", call_id: id, tool, ok, duration_ms: 1200, ...extra },
];
export const edit = (id: string, path: string, added: number, removed: number) =>
	call(id, "Edit", path, true, { files: [{ path, op: "edited", added, removed }] });

export function fold(
	thread: Thread,
	turn: string,
	events: Ev[],
	from: number,
	firstSeq = 1,
	step = 3,
): Thread {
	events.forEach((event, i) => {
		thread = applyLine(
			thread,
			parseLine({ task_id: turn, seq: firstSeq + i, ts: from + i * step, event })!,
		).thread;
	});
	return thread;
}

export interface Spec {
	input: TurnInput;
	events?: Ev[];
	/** Seconds ago the turn began. */
	ago?: number;
	/** Seconds between two of its events. */
	step?: number;
	/** A message still being written. */
	writing?: string;
}

export function turns(...specs: Spec[]): TurnData[] {
	let thread = emptyThread();
	for (const { input, events = [], ago = 90, writing, step } of specs) {
		thread = fold(thread, input.id, events, startOf(ago), 1, step);
		if (writing)
			thread = applyChunk(
				thread,
				parseChunk({
					task_id: input.id,
					message_id: "live",
					offset: 0,
					text: writing,
					after_seq: events.length,
				})!,
			).thread;
	}
	return specs.map(({ input }) => ({ input, turn: thread.turns.find((t) => t.id === input.id) }));
}

export const ANSWER = `Added the discount coupon to the cart and covered it with tests.

- \`src/cart/coupon.ts\` applies the rate to the total
- an expired code is refused with a message

\`\`\`ts
export const total = (items: Item[], coupon?: Coupon) =>
	sum(items) * (1 - (coupon?.rate ?? 0));
\`\`\`

The pull request is ready to open when you want.`;

export const WORK: Ev[] = [
	running,
	say("m0", "I'll read the cart and then add the coupon."),
	...call("a", "Read", "src/cart/cart.ts"),
	...call("b", "Read", "src/cart/checkout.ts"),
	...call("c", "Read", "src/cart/total.ts"),
	...edit("d", "src/cart/coupon.ts", 42, 3),
	...call("e", "Bash", "bun test src/cart"),
];

export const DONE: Ev[] = [...WORK, say("m1", ANSWER, true), done];

/** A capture the call `id` made. */
export const capture = (hash: string, id: string): Ev => ({
	type: "picture",
	hash,
	mime: "image/svg+xml",
	width: 1280,
	height: 800,
	bytes: 9000,
	origin: "browser",
	call_id: id,
});

/**
 * `n` settled turns, each a request, work and an answer: what the bench and the long history draw. The last `pictured`
 * turns carry a picture each.
 */
export function history(n: number, pictured = 0): Spec[] {
	return Array.from({ length: n }, (_, i) => ({
		input: { id: `h${i}`, sent: { text: `Change number ${i + 1}: tidy up the checkout.` } },
		events: [
			running,
			...call("a", "Read", `src/file${i}.ts`),
			...call("b", "Grep", "checkout"),
			...edit("c", `src/file${i}.ts`, 4, 2),
			...(i >= n - pictured ? [capture(`shot${i}`, "c")] : []),
			say("m", i % 3 === 0 ? ANSWER : `Done with change ${i + 1}: \`src/file${i}.ts\` is shorter now.`, true),
			done,
		],
		ago: (n - i) * 60,
	}));
}
