// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { tauriMock } from "../../../../test/tauri.ts";

// #1315: a call another person answered first stays on this desktop as a resolved card: "Answered by Ana · 12:00 · Telegram · Allowed".
// The event is the one hostd really sends (testdata/crew/approval_done_answered_by.json, written by its own test).
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { answeredByOther } = await import("./answeredBy.ts");

const event = JSON.parse(
	readFileSync(
		new URL("../../../../../../testdata/crew/approval_done_answered_by.json", import.meta.url),
		"utf8",
	),
);

describe("what hostd says about a call somebody answered", () => {
	test("another person's answer becomes the line the card keeps", () => {
		expect(answeredByOther(event)).toEqual({
			req: "req-1",
			answer: { allow: true, scope: "once", at: 1772452800 * 1000, by: "Ana", device: "telegram" },
		});
	});

	test("a denial, a timeout and an answer with nobody named are not 'answered by'", () => {
		expect(answeredByOther({ ...event, decision: "deny" }).answer.allow).toBe(false);
		expect(
			answeredByOther({ ...event, decision: "timeout", source: "timeout", answered_by: undefined }),
		).toBeNull();
		expect(answeredByOther({ ...event, answered_by: undefined })).toBeNull();
		expect(answeredByOther({ ev: "agent_approval", req: "r" })).toBeNull();
	});
});
