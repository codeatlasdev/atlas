// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { revealAt } from "./dock.ts";

// A 200 px window over 15 items of 52 px.
const view = (scrollLeft: number) => ({ scrollLeft, clientWidth: 200, scrollWidth: 780 });
const item = (i: number) => ({ offsetLeft: i * 52, offsetWidth: 48 });

test.each([
	["already in view: nothing moves", 100, 3, 100],
	["off to the right: comes in, clear of the soft edge", 0, 6, 6 * 52 + 48 + 28 - 200],
	["off to the left: comes in, clear of the soft edge", 400, 3, 3 * 52 - 28],
	["first: all the way to the start", 400, 0, 0],
	["last: all the way to the end", 0, 14, 580],
	["under the left fade counts as out of view", 100, 2, 76],
])("%s", (_, from, i, to) => {
	expect(revealAt(view(from), item(i))).toBe(to);
});
