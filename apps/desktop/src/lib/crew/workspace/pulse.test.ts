// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { pulseOf } from "./pulse.ts";
import { DECK_CAP, DECK_HEIGHT, deckFaces, deckRoom } from "./deck.ts";

describe("the crew pulse", () => {
	test("counts the crewmates that work and the ones that wait, and nothing else", () => {
		expect(
			pulseOf(["working", "idle", "needs_you", "working", "stale", "offline", "paused", "failed"]),
		).toEqual({ working: 2, needsYou: 1, quiet: false });
	});

	test("a crew where nobody works or waits is quiet; a single waiting crewmate is not", () => {
		expect(pulseOf(["idle", "queued", "stale", "paused"]).quiet).toBe(true);
		expect(pulseOf([]).quiet).toBe(true);
		expect(pulseOf(["idle", "needs_you"]).quiet).toBe(false);
	});
});

describe("the deck", () => {
	test("it is shown only when the free room below the rows holds it, to the pixel", () => {
		expect(deckRoom(600, 600 - DECK_HEIGHT, 5)).toBe(true);
		expect(deckRoom(600, 600 - DECK_HEIGHT + 1, 5)).toBe(false);
		// A long list: the rows alone overflow the column.
		expect(deckRoom(600, 900, 12)).toBe(false);
		// Hidden column (the Board covers it): no height at all.
		expect(deckRoom(0, 0, 5)).toBe(false);
	});

	test("a crew of one is not put on a deck: it would repeat the first mate", () => {
		expect(deckRoom(600, 0, 1)).toBe(false);
		expect(deckRoom(600, 0, 2)).toBe(true);
	});

	const crowd = (kinds) => kinds.map((kind, i) => ({ id: i, kind }));

	test("up to the cap every crewmate stands on it, in list order, with no +N", () => {
		const { shown, more } = deckFaces(crowd(Array(DECK_CAP).fill("idle")));
		expect(shown.map((x) => x.id)).toEqual([...Array(DECK_CAP).keys()]);
		expect(more).toBe(0);
	});

	test("past the cap the ones that need a person or work win a place, and the order stays the list's", () => {
		const kinds = [
			"idle",
			"idle",
			"idle",
			"idle",
			"idle",
			"idle",
			"idle",
			"idle",
			"idle",
			"needs_you",
			"working",
		];
		const { shown, more } = deckFaces(crowd(kinds));
		expect(shown).toHaveLength(DECK_CAP);
		expect(more).toBe(3);
		const ids = shown.map((x) => x.id);
		expect(ids).toContain(9);
		expect(ids).toContain(10);
		expect(ids).toEqual([...ids].sort((a, b) => a - b));
		// The idle ones that make it are the first of the list.
		expect(ids.slice(0, 6)).toEqual([0, 1, 2, 3, 4, 5]);
	});
});
