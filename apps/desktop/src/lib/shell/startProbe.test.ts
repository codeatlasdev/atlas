// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";

await (await import("../../../test/uiKit.ts")).installUiKit();
const { timeView } = await import("./startProbe.ts");

/** A clock whose frames are 16 ms; `onFrame` is what the page does meanwhile. */
function clock(onFrame: (n: number) => void = () => {}) {
	let t = 0;
	let n = 0;
	return { now: () => t, frame: async () => void ((t += 16), onFrame(++n)) };
}

test("a view is timed until the frame after it is on screen", async () => {
	let up = false;
	const c = clock((n) => (up = n >= 3));
	expect(
		await timeView(
			() => {},
			() => up,
			c,
		),
	).toBe(64);
});

test("a view that never shows gives no number", async () => {
	expect(
		await timeView(
			() => {},
			() => false,
			clock(),
		),
	).toBeNull();
});
