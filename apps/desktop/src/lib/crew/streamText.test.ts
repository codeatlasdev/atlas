// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: Atlas Desktop reads the reply of a running task (`crew_text`, `crew_text_since`, R12 #709) exactly as hostd's
// own serializer writes it. The fixtures are produced by Rust (UPDATE_FIXTURES=1 cargo test -p atlas-host
// crew::tests::stream_sync), never by hand: the phone reads the same files.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
	applyChunk,
	applySince,
	hasStream,
	heardMessages,
	parseTextChunk,
	parseTextSince,
	resumePoint,
	STREAM_CAP,
} from "./streamText.ts";

const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../testdata/crew", name), "utf8"));
const chunks = fixture("crew_text_chunks.json").map(parseTextChunk);
const since = fixture("crew_text_since.json");

const spoken = (state) => state.messages.map((m) => m.text).join("");

describe("the capability", () => {
	test("is read from info.caps, and only as a list entry", () => {
		expect(STREAM_CAP).toBe("crew_stream");
		expect(hasStream(["crew_run_events", "crew_stream"])).toBe(true);
		expect(hasStream(["crew_run_events"])).toBe(false);
		expect(hasStream("crew_stream")).toBe(false);
	});
});

describe("a reply that grows chunk by chunk", () => {
	test("every line of the real fixture parses", () => {
		expect(chunks.every((c) => c !== null)).toBe(true);
		expect(chunks[3].end).toBe(true);
		expect(chunks[3].truncated).toBe(true);
		expect(chunks[0].end).toBe(false);
	});

	test("the chunks in order spell the message, offsets counting characters and not bytes", () => {
		let state;
		for (const c of chunks) {
			const out = applyChunk(state, c);
			expect(out.gap).toBe(false);
			state = out.state;
		}
		expect(spoken(state)).toBe("Looking at the failing tests, ol\u00e1 \u2713");
		expect(state.messages[0].chars).toBe(35);
		expect(state.messages[0].ended).toBe(true);
		expect(state.messages[0].truncated).toBe(true);
		// Where it stands among the numbered events: the first chunk's `after_seq`.
		expect(state.messages[0].afterSeq).toBe(3);
	});

	test("a chunk already held, or one that overlaps what is held, changes nothing or adds only what is new", () => {
		const first = applyChunk(undefined, chunks[0]).state;
		expect(applyChunk(first, chunks[0]).state).toBe(first);
		const two = applyChunk(first, chunks[1]).state;
		// The second chunk again, and a version of it that starts three characters early.
		expect(applyChunk(two, chunks[1]).state).toBe(two);
		const early = { ...chunks[1], offset: 11, text: "the" + chunks[1].text };
		expect(spoken(applyChunk(first, early).state)).toBe("Looking at the failing tests, ");
	});

	test("a chunk past what is held is a gap: the state keeps what it has and says where to read from", () => {
		const first = applyChunk(undefined, chunks[0]).state;
		const out = applyChunk(first, chunks[2]);
		expect(out.gap).toBe(true);
		expect(out.state).toBe(first);
		expect(resumePoint(first, chunks[2].message_id)).toEqual({ message: "message-1", offset: 14 });
		// The first chunk of a message seen from the middle: a gap too.
		expect(applyChunk(undefined, chunks[1]).gap).toBe(true);
		expect(resumePoint(undefined, "message-1").offset).toBe(0);
	});

	test("a second message does not touch the first, and every message with text is kept, in order", () => {
		const a = applyChunk(undefined, chunks[0]).state;
		const b = applyChunk(a, { ...chunks[0], message_id: "message-2", text: "Next." }).state;
		expect(b.messages.map((m) => m.text)).toEqual(["Looking at the", "Next."]);
		expect(heardMessages(b).map((m) => m.text)).toEqual(["Looking at the", "Next."]);
		expect(heardMessages(undefined)).toEqual([]);
	});

	test("a push that is not a chunk is not one", () => {
		expect(parseTextChunk({ ev: "crew_text", task_id: "t" })).toBeNull();
		expect(parseTextChunk(null)).toBeNull();
		expect(parseTextChunk({ ...fixture("crew_text_chunks.json")[0], offset: "0" })).toBeNull();
	});
});

describe("what hostd holds, read back", () => {
	test("the real since reply parses and is applied as one message from its start", () => {
		const reply = parseTextSince(since);
		expect(reply.settled).toBe(false);
		expect(reply.messages).toHaveLength(1);
		const state = applySince(undefined, reply);
		expect(state.messages[0].id).toBe("message-1");
		expect(state.messages[0].text).toBe(since.messages[0].text);
		expect(state.messages[0].chars).toBe([...since.messages[0].text].length);
		expect(state.messages[0].ended).toBe(false);
	});

	test("the pushes that follow carry on from it, and the same reply again changes nothing", () => {
		const reply = parseTextSince(since);
		const state = applySince(undefined, reply);
		const held = state.messages[0].chars;
		const next = applyChunk(state, {
			...chunks[0],
			message_id: "message-1",
			offset: held,
			text: " more",
			end: true,
		});
		expect(next.gap).toBe(false);
		expect(next.state.messages[0].text).toBe(since.messages[0].text + " more");
		expect(next.state.messages[0].ended).toBe(true);
		expect(spoken(applySince(next.state, reply))).toBe(spoken(next.state));
	});

	test("a settled task has no text of its own: the task holds the reply", () => {
		expect(
			applySince(
				{ messages: [{ id: "m", text: "x", chars: 1, ended: false, truncated: false }] },
				{
					messages: [],
					settled: true,
					more: false,
				},
			),
		).toBeUndefined();
	});

	test("a reply that is not one is not one", () => {
		expect(parseTextSince({ messages: [{ message_id: "m" }] })).toBeNull();
		expect(parseTextSince(null)).toBeNull();
	});
});
