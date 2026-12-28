// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The transcript's place: a row above the reader changes size (a fold, a late measure, a picture) and what they read
 * stays where it is; the jump button counts only what is new.
 */
import { describe, expect, test } from "bun:test";
import { Heights } from "#lib/virtual.ts";
import { anchors, newSince, restore } from "./scroll.ts";

function heights(keys: string[], sizes: Record<string, number> = {}) {
	const h = new Heights(100);
	h.resize(keys.length, keys);
	keys.forEach((k, i) => sizes[k] && h.set(i, sizes[k]));
	return h;
}

describe("anchor", () => {
	const keys = ["a", "b", "c", "d"];

	test("a row above grows: the same row stays at the same place", () => {
		const h = heights(keys);
		const held = anchors(keys, h, 250, 200);
		h.set(0, 340);
		expect(restore(held, keys, h)).toBe(250 + 240);
	});

	test("rows inserted above (older history) keep the reader's row", () => {
		const held = anchors(keys, heights(keys), 150, 200);
		const next = ["y", "z", ...keys];
		expect(restore(held, next, heights(next))).toBe(350);
	});

	test("the row being read folds away: the next survivor holds the place", () => {
		const held = anchors(keys, heights(keys), 150, 300);
		const next = ["a", "fold", "c", "d"];
		// `c` was 50px below the top edge; it still is.
		expect(restore(held, next, heights(next, { fold: 20 }))).toBe(120 - 50);
	});

	test("nothing of what was seen remains", () => {
		expect(restore(anchors(keys, heights(keys), 0, 100), ["z"], heights(["z"]))).toBeUndefined();
	});
});

describe("newSince", () => {
	test("counts rows the reader has not had, not the live row nor a fold of seen ones", () => {
		const seen = new Set(["t1:sent", "t1:a", "t1:b"]);
		const rows = [
			{ key: "t1:sent" },
			{ key: "t1:fold", quiet: true },
			{ key: "t1:m" },
			{ key: "t2:sent" },
			{ key: "t2:live", quiet: true },
		];
		expect(newSince(seen, rows)).toBe(2);
	});
});
