// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import events from "../__fixtures__/machine_pressure.json";

const { causeText, pressureWarning } = await import("./pressure.ts");
const [started, over] = events;
const on = { enabled: true, sound: true, suppressWhenFocused: true, pressure: true };
const away = { focused: false, warned: false };

test("one warning names the cause hostd sent, and one quiet note says it is over", () => {
	const first = pressureWarning(started, on, away);
	expect(first).toMatchObject({ banner: true, sound: true });
	expect(first.body).toBe("omp in shop is using 3.0 GB.");
	expect(pressureWarning(over, on, { focused: false, warned: true })).toMatchObject({
		sound: false,
		banner: true,
	});
	// An end whose start was never said is not news.
	expect(pressureWarning(over, on, away)).toBeNull();
});

test("the off switch and the notifications switch silence it, and looking at Atlas holds back the banner", () => {
	expect(pressureWarning(started, { ...on, pressure: false }, away)).toBeNull();
	expect(pressureWarning(started, { ...on, enabled: false }, away)).toBeNull();
	expect(pressureWarning(started, on, { focused: true, warned: false }).banner).toBe(false);
	expect(pressureWarning(started, { ...on, suppressWhenFocused: false }, { focused: true }).banner).toBe(
		true,
	);
});

test("a cause without a project, or none at all, still reads as a sentence", () => {
	expect(causeText({ name: "Xcode", project: null, session: null, mem: 2 ** 30 })).toBe(
		"Xcode is using 1.0 GB.",
	);
	expect(causeText(null)).toBe("Open Machine to see what is using it.");
});
