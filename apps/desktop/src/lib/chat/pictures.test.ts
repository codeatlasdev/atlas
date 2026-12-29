// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Pictures in the conversation (atlas#1544, amendment 2 §F, activity.md R1-R4): each shows in its step, a running step
 * shows its newest on a stage, a finished one folds into a strip that no fold ever hides.
 */
import { describe, expect, test } from "bun:test";
import { applyLine, applyPeek, emptyThread, type Thread } from "./model.ts";
import { conversationPictures, pairOf } from "./pictures.ts";
import { viewTurn, type Block, type TurnInput } from "./view.ts";
import { previewOf } from "./tools.ts";
import { callText } from "./words.ts";
import { parseLine, parsePeek } from "./wire.ts";

type Ev = Record<string, unknown>;
function run(events: Ev[]): Thread {
	let thread = emptyThread();
	events.forEach((event, i) => {
		thread = applyLine(thread, parseLine({ task_id: "t1", seq: i + 1, ts: 1000 + i, event })!).thread;
	});
	return thread;
}
const view = (events: Ev[], input: Partial<TurnInput> = {}) =>
	viewTurn(run(events).turns[0], { id: "t1", ...input });

const running = { type: "phase", phase: "running" };
const done = { type: "phase", phase: "done" };
const start = (id: string) => ({ type: "tool_started", call_id: id, tool: "browser", summary: "/cart" });
const end = (id: string) => ({ type: "tool_ended", call_id: id, tool: "browser", ok: true });
const picture = (hash: string, extra: Ev = {}) => ({
	type: "picture",
	hash,
	name: `${hash}.png`,
	mime: "image/png",
	width: 780,
	height: 600,
	bytes: 9000,
	origin: "browser",
	target: "http://localhost:3000/cart",
	...extra,
});
const hashes = (b: Block | undefined) => (b && "pictures" in b ? b.pictures?.map((p) => p.hash) : undefined);
const kinds = (blocks: Block[]) => blocks.map((b) => b.kind);

describe("pictures", () => {
	test("a running step shows its pictures at once, on one stage, the same bytes once", () => {
		const v = view([
			running,
			start("a"),
			picture("h1", { call_id: "a" }),
			picture("h2", { call_id: "a" }),
			picture("h1", { call_id: "a" }),
		]);
		expect(kinds(v.blocks)).toEqual(["stage"]);
		expect(hashes(v.blocks[0])).toEqual(["h1", "h2"]);
	});

	test("a finished step keeps them in a strip on its own line, and they do not split a group", () => {
		const v = view([
			running,
			start("a"),
			picture("h1", { call_id: "a" }),
			end("a"),
			start("b"),
			end("b"),
			picture("h2", { call_id: "b" }),
		]);
		// While the turn runs, the last one looked at stays large under the steps.
		expect(kinds(v.blocks)).toEqual(["group", "stage"]);
		// The one before it, of the same page, is under the comparison and in no strip meanwhile.
		expect(hashes(v.blocks[0])).toBeUndefined();
		expect(hashes(v.blocks[1])).toEqual(["h2"]);
	});

	test("a folded turn never hides them: the strip stands outside the fold", () => {
		const v = view([
			running,
			start("a"),
			picture("h1", { call_id: "a" }),
			end("a"),
			{ type: "message", id: "m", text: "Done.", last: true },
			done,
		]);
		expect(kinds(v.blocks)).toEqual(["fold", "strip", "message"]);
		expect(hashes(v.blocks[1])).toEqual(["h1"]);
	});

	test("a picture with no step still stands where it happened", () => {
		const v = view([
			running,
			{ type: "message", id: "m", text: "Look:" },
			picture("h1", { origin: "made" }),
			done,
		]);
		expect(kinds(v.blocks)).toEqual(["message", "strip"]);
	});

	test("the viewer walks every picture of the conversation, saying what took it and when", () => {
		const thread = run([
			running,
			start("a"),
			picture("h1", { call_id: "a" }),
			end("a"),
			picture("h2", { target: "other" }),
			picture("h3"),
			done,
		]);
		const all = conversationPictures([{ input: { id: "t1" }, turn: thread.turns[0] }]);
		expect(all.map((s) => s.picture.hash)).toEqual(["h1", "h2", "h3"]);
		expect(all[0]).toMatchObject({ tool: "browser", at: 1_002_000 });
		const pair = (i: number) => pairOf(all, i)?.map((s) => s.picture.hash);
		expect(pair(2)).toEqual(["h1", "h3"]);
		// From the first of a target, the comparison is with how it ended up.
		expect(pair(0)).toEqual(["h1", "h3"]);
		expect(pair(1)).toBeUndefined();
	});

	test("a running call's previews are only what events carried, and go when it ends", () => {
		let thread = run([running, { ...start("a"), tool: "Bash" }]);
		thread = applyPeek(
			thread,
			parsePeek({ turn: "t1", call_id: "a", lines: ["1", "2", "3", "4", "5", "6", "7"] })!,
		);
		const call = () => thread.turns[0]!.items.find((i) => i.kind === "tool")!;
		expect(previewOf(call() as never)).toEqual(["2", "3", "4", "5", "6", "7"]);
		thread = applyLine(
			thread,
			parseLine({ task_id: "t1", seq: 3, ts: 3, event: end("a"), detail: { output: "ok" } })!,
		).thread;
		expect(call()).toMatchObject({ output: "ok" });
		expect(previewOf(call() as never)).toEqual([]);
		expect(previewOf({ tool: "Edit", input: { old_string: "a\nb", new_string: "c" } })).toEqual([
			"- a",
			"- b",
			"+ c",
		]);
		expect(previewOf({ tool: "Read", input: { file_path: "x" } })).toEqual([]);
	});

	test("hostd's verb and object name the call before a guess from the tool", () => {
		const thread = run([
			running,
			{ ...start("a"), tool: "mcp__x__do", summary: "q", verb: "search", object: "applyCoupon" },
		]);
		expect(callText(thread.turns[0]!.items[0] as never, true)).toBe("Searching for applyCoupon");
	});

	test("a picture without a hash is not one", () => {
		expect(view([running, picture("")]).blocks).toEqual([]);
	});
});
