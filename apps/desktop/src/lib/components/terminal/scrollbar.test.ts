// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { dragOffset, keyScroll } from "./scrollbar.ts";

describe("terminal scrollbar", () => {
	// 400 px of track hold 200 lines (40 on screen, 160 of history): 2 px a line.
	test("the thumb follows the pointer and stops at both ends", () => {
		expect(dragOffset(50, 20, 400, 40, 160)).toBe(40);
		expect(dragOffset(50, -20, 400, 40, 160)).toBe(60);
		expect(dragOffset(50, 1000, 400, 40, 160)).toBe(0);
		expect(dragOffset(50, -1000, 400, 40, 160)).toBe(160);
	});

	test("the keys a scrollbar answers", () => {
		expect(keyScroll("ArrowUp", 160, 160)).toEqual({ offset: 160 });
		expect(keyScroll("ArrowDown", 5, 160)).toEqual({ offset: 4 });
		expect(keyScroll("End", 5, 160)).toBe("bottom");
		expect(keyScroll("a", 5, 160)).toBeNull();
	});
});
