// @ts-nocheck
import { describe, expect, test } from "bun:test";
import { actionLabel, elapsed, finishedLabel } from "./boardText.ts";

describe("elapsed", () => {
	test("seconds, minutes, minutes with seconds", () => {
		expect(elapsed(0, 45_000)).toBe("45s");
		expect(elapsed(0, 120_000)).toBe("2m");
		expect(elapsed(0, 83_000)).toBe("1m 23s");
	});
	test("a long task counts hours and days, not 185 minutes", () => {
		expect(elapsed(0, 3 * 3600_000 + 5 * 60_000 + 12_000)).toBe("3h 5m");
		expect(elapsed(0, 26 * 3600_000)).toBe("1d 2h");
	});
	test("no start time or a start in the future is empty / zero", () => {
		expect(elapsed(undefined, 5_000)).toBe("0s");
		expect(elapsed(10_000, 5_000)).toBe("");
	});
});

describe("finishedLabel", () => {
	const NOW = new Date(2026, 9, 29, 15, 0).getTime();
	test("no timestamp is empty", () => {
		expect(finishedLabel(undefined, NOW)).toBe("");
	});
	test("today is a time alone, another day says which day (a 7-day Done shows older cards)", () => {
		const today = new Date(2026, 9, 29, 9, 5).getTime();
		const tuesday = new Date(2026, 9, 27, 9, 5).getTime();
		const timeOnly = finishedLabel(today, NOW);
		expect(timeOnly).toMatch(/9:05|09:05/);
		const earlier = finishedLabel(tuesday, NOW);
		expect(earlier).toMatch(/9:05|09:05/);
		expect(earlier.length).toBeGreaterThan(timeOnly.length);
	});
});

describe("actionLabel", () => {
	const card = (action, pending_approval = false) => ({ task: { action }, crewmate: { pending_approval } });
	test("a missing action is approval or generic input", () => {
		expect(actionLabel(card(undefined, true))).toBe("Wants approval");
		expect(actionLabel(card(undefined))).toBe("Needs input");
	});
	test("each action kind has its line", () => {
		expect(actionLabel(card({ kind: "input", label: "Your name?" }))).toBe("Your name?");
		expect(actionLabel(card({ kind: "choose", question: "Which one?" }))).toBe("Which one?");
		expect(actionLabel(card({ kind: "connect_github" }))).toBe("Connect GitHub");
		expect(actionLabel(card({ kind: "provide_secret", label: "API key" }))).toBe("API key");
		expect(actionLabel(card({ kind: "sign_in_engine", engine: "claude" }))).toBe("Sign in to claude");
		expect(actionLabel(card({ kind: "add_trigger" }))).toBe("Add trigger");
		expect(actionLabel(card({ kind: "refused", reasons: ["x"] }))).toBe("Work refused");
		expect(actionLabel(card({ kind: "something_new" }))).toBe("Needs input");
	});
});
