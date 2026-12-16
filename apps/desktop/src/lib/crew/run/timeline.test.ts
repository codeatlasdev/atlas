// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { applyRun, parseRunLine } from "#lib/crew/runEvents.ts";
import { applyChunk, parseTextChunk } from "#lib/crew/streamText.ts";
import { buildTimeline, prLink, stepLines, toolsUsed } from "./timeline.ts";

// What a crewmate did and said, as one ordered list, from the fixtures hostd's own serializer wrote: the run events of a
// terminal task (calls at events 2 and 4) and the streamed reply (`after_seq`: the number of the event the message follows).
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../../testdata/crew", name), "utf8"));
const terminal = fixture("crew_run_terminal.json");
const approvals = fixture("crew_run_approval.json");
const chunks = fixture("crew_text_chunks.json");

const runOf = (lines) => lines.reduce((s, raw) => applyRun(s, parseRunLine(raw)).state, undefined);
const textOf = (list) => list.reduce((s, c) => applyChunk(s, c).state, undefined);
const kinds = (items) => items.map((i) => i.kind);

describe("the timeline", () => {
	test("puts a message between the calls it fell between, by `after_seq`, and keeps every message", () => {
		const run = runOf(terminal.slice(0, 5));
		// message-1 began after event 3 (between the first call, event 2, and the second, event 4); message-2 after event 5.
		const first = parseTextChunk(chunks[0]);
		const second = { ...first, message_id: "message-2", after_seq: 5, text: "Both ran." };
		const items = buildTimeline(run, textOf([first, second]));
		expect(kinds(items)).toEqual(["tools", "text", "tools", "text"]);
		expect(items[0].rows.map((r) => r.tool)).toEqual(["Bash"]);
		expect(items[2].rows.map((r) => r.tool)).toEqual(["Edit"]);
		expect(items.filter((i) => i.kind === "text").map((i) => i.text)).toEqual([
			"Looking at the",
			"Both ran.",
		]);
	});

	// Regression (dogfood B8): a task cancelled at its card keeps the text streamed while the reply was written, and the
	// thread showed the `ATLAS_ACTION: {...}` line meant for Atlas under the outcome.
	test("the ATLAS_ACTION line of a streamed reply is not shown, nor a message that is only that line", () => {
		const first = parseTextChunk(chunks[0]);
		const action = 'ATLAS_ACTION: {"kind":"connect_github","reason":"to clone"}';
		const said = { ...first, text: `Preciso de acesso ao GitHub.\n${action}`, end: true };
		const only = { ...first, message_id: "message-2", after_seq: 5, text: action, end: true };
		const items = buildTimeline(undefined, textOf([said, only]), true);
		expect(items.map((i) => i.text)).toEqual(["Preciso de acesso ao GitHub."]);
		// The line while it is still arriving never shows either.
		const arriving = { ...first, text: "Já volto.\nATLAS_ACT", end: false };
		expect(buildTimeline(undefined, textOf([arriving])).map((i) => i.text)).toEqual(["Já volto."]);
		// A reply that merely mentions the word is left alone.
		const mention = { ...first, text: "O ATLAS_ACTION: aparece no meio da frase", end: true };
		expect(buildTimeline(undefined, textOf([mention]), true).map((i) => i.text)).toEqual([mention.text]);
	});

	test("only the last message that has not ended is open; a settled task has none", () => {
		const first = parseTextChunk(chunks[0]);
		const ended = { ...first, message_id: "m0", after_seq: 1, end: true };
		const text = textOf([ended, first]);
		const open = buildTimeline(runOf(terminal.slice(0, 5)), text).filter((i) => i.kind === "text");
		expect(open.map((i) => i.open)).toEqual([false, true]);
		const settled = buildTimeline(runOf(terminal.slice(0, 5)), text, true).filter((i) => i.kind === "text");
		expect(settled.map((i) => i.open)).toEqual([false, false]);
	});

	test("a message read back with `crew_text_since` (it says no place) stands after everything placed", () => {
		const first = { ...parseTextChunk(chunks[0]), after_seq: 0 };
		const items = buildTimeline(runOf(terminal.slice(0, 5)), textOf([first]));
		expect(kinds(items)).toEqual(["tools", "text"]);
	});

	test("answered approvals stand where they were held; one still waiting is not a row", () => {
		const items = buildTimeline(runOf(approvals), undefined);
		expect(items.map((i) => [i.kind, i.entry.decision])).toEqual([
			["approval", "allow"],
			["approval", "deny"],
		]);
		expect(buildTimeline(runOf(approvals.slice(0, 2)), undefined)).toEqual([]);
	});

	test("nothing heard and nothing run is an empty list", () => {
		expect(buildTimeline(undefined, undefined)).toEqual([]);
	});
});

describe("folding reads and searches", () => {
	const row = (tool, status = "ok") => ({ callId: tool + Math.random(), tool, status, startedAt: 1, seq: 1 });

	test("consecutive reads are one line with a count, searches another; writes and commands stay apart", () => {
		const lines = stepLines([
			row("Read"),
			row("Read"),
			row("Read"),
			row("Grep"),
			row("Glob"),
			row("Edit"),
			row("Bash"),
			row("Read"),
		]);
		expect(lines.map((l) => (l.kind === "fold" ? [l.class, l.rows.length] : [l.row.tool]))).toEqual([
			["read", 3],
			["search", 2],
			["Edit"],
			["Bash"],
			["Read"],
		]);
	});

	test("a fold is running while any of its calls runs, and failed when one failed", () => {
		expect(stepLines([row("Read"), row("Read", "running")])[0].status).toBe("running");
		expect(stepLines([row("Read", "failed"), row("Read")])[0].status).toBe("failed");
		expect(stepLines([row("Read"), row("Read")])[0].status).toBe("ok");
	});

	test("the tools a task used, most used first", () => {
		const rows = [row("Read"), row("Bash"), row("Read"), row("mcp__atlas__capture"), row("Edit")];
		expect(toolsUsed(rows, 2)).toEqual({ names: ["Read", "Bash"], more: 2 });
		expect(toolsUsed([])).toEqual({ names: [], more: 0 });
	});
});

describe("the pull request of a result", () => {
	test("is the review's link, else the first GitHub pull request URL the reply names", () => {
		expect(prLink("see https://github.com/o/r/pull/12 and https://github.com/o/r/pull/13")).toBe(
			"https://github.com/o/r/pull/12",
		);
		expect(prLink("see https://github.com/o/r/pull/12", "https://github.com/o/r/pull/99")).toBe(
			"https://github.com/o/r/pull/99",
		);
		expect(prLink("opened an issue https://github.com/o/r/issues/3")).toBeUndefined();
		expect(prLink(undefined)).toBeUndefined();
	});
});
