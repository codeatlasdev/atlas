import { describe, expect, test } from "bun:test";
import type { VoiceSpec } from "../lib/types.ts";
import { vtt } from "../render.ts";
import { spokenText, voiceKey } from "./voice.ts";

const voice: VoiceSpec = { id: "v", tag: "", stability: 0.3, similarity: 0.8, model: "eleven_v4", lufs: -14, lines: [] };
const line = { id: "yes", at: 1, text: "You say yes.", said: "[cheerful] You say yes." };

describe("a line that says how it is spoken", () => {
	test("the voice gets the directions, the captions never show them", () => {
		expect(spokenText(voice, line)).toBe("[cheerful] You say yes.");
		const captions = vtt({ aspect: "16:9", out: "x", scenes: [], captions: { vtt: true, burned: false }, voice: { ...voice, lines: [line] } }, { yes: 1 });
		expect(captions).toContain("You say yes.");
		expect(captions).not.toContain("[cheerful]");
	});
	test("another direction is another take, or an edited delivery would play the old audio", () => {
		expect(voiceKey(voice, { ...line, said: "[sad] You say yes." })).not.toBe(voiceKey(voice, line));
	});
	test("a film with one tag for every line sends what it always sent", () => {
		expect(spokenText({ ...voice, tag: "[warm]" }, { id: "a", at: 0, text: "Hi." })).toBe("[warm] Hi.");
	});
});
