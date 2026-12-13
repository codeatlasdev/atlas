// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../test/setup.ts";
import { expect, jest, test } from "bun:test";

// #1186: Bun's fake timers swallow the zero-delay timeout happy-dom had batched, and happy-dom then queued every later
// `setTimeout(fn, 0)` behind that dead batch: green alone and under `--parallel` (a process per file), a hang for
// whichever file ran after a fake-timer suite that left a zero-delay timeout pending.
const zeroDelayFires = async () => {
	let fired = false;
	setTimeout(() => (fired = true), 0);
	await Bun.sleep(20);
	return fired;
};

test("a zero-delay timeout still pending when the fake timers end does not stop the ones after it", async () => {
	jest.useFakeTimers();
	setTimeout(() => {}, 0);
	jest.useRealTimers();
	expect(await zeroDelayFires()).toBe(true);
});

test("the next file's zero-delay timeouts fire (what the tour and the crew setup wait on)", async () => {
	expect(await zeroDelayFires()).toBe(true);
});
