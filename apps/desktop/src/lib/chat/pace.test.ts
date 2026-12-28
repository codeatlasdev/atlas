// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** Streaming text appears by whole words and never lags more than one window behind what arrived. */
import { describe, expect, test } from "bun:test";
import { WINDOW_MS, revealed } from "./pace.ts";

const text = "alpha beta gamma delta epsilon";

describe("revealed", () => {
	test("never cuts a word", () => {
		for (let ms = 0; ms < WINDOW_MS; ms += 7) {
			const n = revealed(text, 0, ms);
			expect(n === 0 || n === text.length || /\s/.test(text[n]!) || /\s/.test(text[n - 1]!)).toBe(true);
		}
	});

	test("everything has arrived by the end of the window, however long", () => {
		expect(revealed(text, 0, WINDOW_MS)).toBe(text.length);
		expect(revealed("x ".repeat(5000), 12, WINDOW_MS + 1)).toBe(10_000);
	});

	test("never goes back", () => {
		let held = 0;
		for (let ms = 0; ms <= WINDOW_MS; ms += 16) {
			const next = revealed(text, held, ms);
			expect(next).toBeGreaterThanOrEqual(held);
			held = next;
		}
	});

	test("a word longer than a window still shows", () => {
		expect(revealed("a".repeat(400), 0, WINDOW_MS)).toBe(400);
	});
});
