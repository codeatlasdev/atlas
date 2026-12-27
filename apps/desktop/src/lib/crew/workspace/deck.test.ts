// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { DECK_CAP, deckFaces } from "./deck.ts";

describe("the deck", () => {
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
