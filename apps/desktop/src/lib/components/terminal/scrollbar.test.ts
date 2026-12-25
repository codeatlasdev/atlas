// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { dragOffset, keyScroll, trackClick, nearEdge } from "./scrollbar.ts";

describe("terminal scrollbar", () => {
	// 400 px hold 200 lines (40 on screen, 160 of history).
	test("the thumb follows the pointer and stops at both ends", () => {
		expect(dragOffset(50, 20, 400, 40, 160)).toBe(40);
		expect(dragOffset(50, -20, 400, 40, 160)).toBe(60);
		expect(dragOffset(50, 1000, 400, 40, 160)).toBe(0);
		expect(dragOffset(50, -1000, 400, 40, 160)).toBe(160);
	});

	// 40 of 200 lines on 400 px: the thumb is 79 px, at the bottom of the track when the view is at offset 0.
	test("a press beside the thumb pages towards it, one on the thumb drags", () => {
		expect(trackClick(100, 400, 0, 40, 160)).toBe("pageUp");
		expect(trackClick(390, 400, 160, 40, 160)).toBe("pageDown");
		expect(trackClick(350, 400, 0, 40, 160)).toBeNull();
		// A long history keeps a thumb big enough to grab, and the drag still spans the whole history.
		expect(dragOffset(0, -366, 400, 40, 100_000)).toBe(100_000);
	});

	test("the keys a scrollbar answers", () => {
		expect(keyScroll("ArrowUp", 160, 160)).toEqual({ offset: 160 });
		expect(keyScroll("ArrowDown", 5, 160)).toEqual({ offset: 4 });
		expect(keyScroll("End", 5, 160)).toBe("bottom");
		expect(keyScroll("a", 5, 160)).toBeNull();
	});
});

// #1441: the thumb has to be reachable from the live bottom.
test("the pointer near the right edge is on the scrollbar", () => {
	expect([790, 800, 785, 801].map((x) => nearEdge(x, 800))).toEqual([true, true, false, false]);
});
