/**
 * The chat's budgets (contract §4, amendment 1 §D), measured in the engine the app draws with: a conversation opened
 * from its lines, a reply streaming into it as hostd sends one (a chunk every 150 ms at most), and the page left alone.
 */
import { flushSync, mount } from "svelte";
import * as fx from "#lib/chat/fixtures.ts";
import { applyChunk, applyLine, emptyThread, type Thread } from "#lib/chat/model.ts";
import type { TurnData } from "#lib/chat/rows.ts";
import { parseChunk, parseLine } from "#lib/chat/wire.ts";
import Harness from "./Harness.svelte";

// Every timer and frame the page asks for, to prove an idle conversation asks for none.
const asked = { timeout: 0, interval: 0, frame: 0 };
const real = {
	timeout: window.setTimeout.bind(window),
	interval: window.setInterval.bind(window),
	frame: window.requestAnimationFrame.bind(window),
};
window.setTimeout = ((...a: Parameters<typeof setTimeout>) => (asked.timeout++, real.timeout(...a))) as never;
window.setInterval = ((...a: Parameters<typeof setInterval>) => (
	asked.interval++,
	real.interval(...a)
)) as never;
window.requestAnimationFrame = (f) => (asked.frame++, real.frame(f));

const sleep = (ms: number) => new Promise((done) => real.timeout(done, ms));
/** hostd's `FLUSH_AFTER`: how often the text of a reply being written arrives. */
const EVERY_MS = 150;
/** While frames are watched, as much time without text follows this many chunks. */
const STILL_EVERY = 20;
/** One frame: how long it took, whether nothing was arriving, and what the chunk drawn in it cost. */
interface Frame {
	ms: number;
	still: boolean;
	chunk?: number;
}
const at = (list: number[], q: number) => list.toSorted((a, b) => a - b)[Math.floor(q * (list.length - 1))]!;
const round = (n: number) => Math.round(n * 10) / 10;

function open(turnCount: number) {
	// Fifty pictures in the conversation (amendment 1 §D as amended).
	const specs = fx.history(turnCount, 50);
	const target = document.getElementById("app")!;

	const opened = performance.now();
	// What opening a conversation does: read every line of the record, then draw.
	let thread: Thread = emptyThread();
	specs.forEach(
		({ input, events = [], ago }) => (thread = fx.fold(thread, input.id, events, fx.startOf(ago!))),
	);
	const byId = new Map(thread.turns.map((t) => [t.id, t]));
	let turns: TurnData[] = specs.map(({ input }) => ({ input, turn: byId.get(input.id) }));
	const folded = performance.now() - opened;
	const view = mount(Harness, { target, props: { initial: turns } });
	flushSync();
	void document.body.offsetHeight;
	const painted = performance.now() - opened;
	return { thread, turns, view, target, folded, painted };
}

const nodes = () => document.getElementsByTagName("*").length;

/** The reply of the live turn, `deltas` chunks of it, as far apart as hostd sends them. */
async function stream(
	deltas: number,
	grow: (message: number, offset: number, text: string) => void,
	settle: (message: number, text: string) => void,
) {
	const costs: number[] = [];
	const frames: Frame[] = [];
	let last = 0;
	/** Nothing arrives: the same page, conversation and machine, to tell a frame the chat lost from one it did not. */
	let still = false;
	let chunk = { at: 0, ms: 0 };
	// Watching every frame costs processor time of its own: frames are watched first, the processor after.
	let watching = true;
	const watch = (t: number) => {
		// `chunk` is the last one written: the frame that shows it is the first to end after it.
		if (last) frames.push({ ms: t - last, still, chunk: chunk.at > last - 1 ? chunk.ms : undefined });
		last = t;
		if (watching) real.frame(watch);
	};
	real.frame(watch);
	let offset = 0;
	let message = 0;
	const piece = "A sentence about the change, with `code` in it. ";
	let midNodes = 0;
	for (let i = 0; i < deltas; i++) {
		if (i === Math.floor(deltas / 3)) {
			watching = false;
			window.__quiet = true;
		} else if (watching && i > 0 && i % STILL_EVERY === 0) {
			still = true;
			await sleep(STILL_EVERY * EVERY_MS);
			still = false;
		}
		// Messages end like real ones do: a long reply is many paragraphs, not one block.
		const text = i % 6 === 5 ? `${piece}\n\n` : piece;
		const start = performance.now();
		grow(message, offset, text);
		chunk = { at: start, ms: performance.now() - start };
		costs.push(chunk.ms);
		offset += [...text].length;
		if (i % 40 === 39) {
			settle(message, piece.repeat(4));
			message++;
			offset = 0;
		}
		if (i === Math.floor(deltas / 2)) midNodes = nodes();
		await sleep(EVERY_MS);
	}
	return { costs, frames, midNodes };
}

async function run(turnCount: number, deltas: number) {
	let { thread, turns, view, target, folded, painted } = open(turnCount);
	await sleep(600);
	const openNodes = nodes();

	// Streaming: a turn that works, its reply arriving in pieces.
	const id = "live";
	let seq = 0;
	const line = (event: fx.Ev) =>
		(thread = applyLine(
			thread,
			parseLine({ task_id: id, seq: ++seq, ts: Date.now() / 1000, event })!,
		).thread);
	const input = { id, sent: { text: "Explain everything you changed, at length." } };
	line(fx.running);
	for (const e of fx.call("a", "Read", "src/cart.ts")) line(e);
	const history = turns;
	const push = () => {
		turns = [...history, { input, turn: thread.turns.at(-1) }];
		view.set(turns);
		flushSync();
		void target.offsetHeight;
	};
	push();

	const { costs, frames, midNodes } = await stream(
		deltas,
		(message, offset, text) => {
			thread = applyChunk(
				thread,
				parseChunk({ task_id: id, message_id: `m${message}`, offset, text, after_seq: seq })!,
			).thread;
			push();
		},
		(message, text) => line({ type: "message", id: `m${message}`, text, truncated: true }),
	);
	window.__quiet = false;
	const streamNodes = nodes();

	line({ type: "message", id: "end", text: "Done.", last: true });
	line(fx.done);
	push();
	await sleep(1500);
	const before = { ...asked };
	await sleep(3000);
	return report({
		turnCount,
		deltas,
		folded,
		painted,
		costs,
		frames,
		openNodes,
		midNodes,
		streamNodes,
		before,
	});
}

function summary(frames: Frame[]) {
	const ms = frames.map((f) => f.ms);
	return {
		p50: round(at(ms, 0.5)),
		p95: round(at(ms, 0.95)),
		max: round(at(ms, 1)),
		missed: ms.filter((f) => f >= 25).length,
		/** Which frames were late, and the cost of the chunk drawn in each: at the start is warm-up, spread out is not. */
		missedAt: frames.flatMap((f, i) =>
			f.ms >= 25
				? [`${i}:${Math.round(f.ms)}ms${f.chunk === undefined ? "" : ` chunk ${round(f.chunk)}`}`]
				: [],
		),
		of: ms.length,
	};
}

function report(r: {
	turnCount: number;
	deltas: number;
	folded: number;
	painted: number;
	costs: number[];
	frames: Frame[];
	openNodes: number;
	midNodes: number;
	streamNodes: number;
	before: typeof asked;
}) {
	const { costs, frames, before } = r;
	return {
		turns: r.turnCount,
		deltas: r.deltas,
		foldMs: round(r.folded),
		firstPaintMs: round(r.painted),
		deltaMs: {
			mean: round(costs.reduce((n, c) => n + c, 0) / costs.length),
			p95: round(at(costs, 0.95)),
			max: round(at(costs, 1)),
		},
		frameMs: summary(frames.filter((f) => !f.still)),
		/** The same, while nothing arrives. */
		stillFrameMs: summary(frames.filter((f) => f.still)),
		domNodes: { opened: r.openNodes, midStream: r.midNodes, endStream: r.streamNodes },
		idle3s: {
			timeouts: asked.timeout - before.timeout,
			intervals: asked.interval - before.interval,
			frames: asked.frame - before.frame,
		},
	};
}

declare global {
	interface Window {
		__bench: (turns: number, deltas: number) => void;
		__result?: Awaited<ReturnType<typeof run>>;
		/** The stream is being measured for processor time: nothing else of the bench runs. */
		__quiet?: boolean;
	}
}
window.__bench = (turns, deltas) => void run(turns, deltas).then((r) => (window.__result = r));
