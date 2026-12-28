// @ts-nocheck
import { describe, expect, test } from "bun:test";
import { m } from "#lib/i18n/m.ts";
import { inLocale } from "../../../../test/locale.ts";
import words from "../../../../../../testdata/crew/crew_task_words.json" with { type: "json" };
import { actionLabel, elapsed, finishedLabel, queuedLabel } from "./boardText.ts";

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

describe("queuedLabel", () => {
	test("a plain queue says nothing (the column is Queued), a task waiting for something says what", () => {
		expect(queuedLabel({})).toBe("");
		expect(queuedLabel({ waiting_for: undefined })).toBe("");
		expect(queuedLabel({ waiting_for: "server busy" })).toBe("Queued · server busy");
	});

	// The owner's message sat under a bare "x" while hostd cleaned up after the task before it.
	// Every reason hostd sends (`Stage` codes) reads as words in both languages, never an empty or English line in pt-BR.
	test("each step hostd can name has its own line in both languages", async () => {
		const codes = [
			"cleaning_previous",
			"cleanup_stuck",
			"previous_gate",
			"checking_engine",
			"getting_project",
			"preparing_workspace",
			"server_busy",
			"group_busy",
		];
		const lines = () => codes.map((code) => queuedLabel({ stage: { code, since: 0 } }));
		let en: string[] = [];
		await inLocale("en", () => {
			en = lines();
		});
		await inLocale("pt-BR", () => {
			for (const [i, line] of lines().entries()) {
				expect(line, codes[i]).toBeTruthy();
				expect(line, codes[i]).not.toBe(en[i]);
			}
		});
		expect(new Set(en).size).toBe(codes.length);
	});

	test("a task held by a step says which, for how long once that is long, and an unknown step falls back", () => {
		const since = 1_000;
		const stage = { code: "cleaning_previous", since };
		expect(queuedLabel({ stage }, since * 1000 + 3_000)).toBe("Finishing the previous task");
		expect(queuedLabel({ stage }, since * 1000 + 80_000)).toBe("Finishing the previous task · 1m 20s");
		expect(queuedLabel({ stage: { code: "a_newer_one", since }, waiting_for: "server busy" })).toBe(
			"Queued · server busy",
		);
		expect(queuedLabel({ stage: { code: "a_newer_one", since } })).toBe("");
	});

	// hostd's `waiting_for` is its own English word, not a message: the one value it sends today (the `BUSY` constant,
	// written to testdata/crew/crew_task_words.json by hostd's test) must be the catalog's message in the user's
	// language, and a value this build has never heard of is shown as sent.
	const busy = words.waiting_for.server_busy;

	test("hostd's busy word is translated, not shown raw", async () => {
		expect(busy).toBeTruthy();
		await inLocale("pt-BR", () => {
			expect(queuedLabel({ waiting_for: busy })).toBe(m.crew_workspace_board_queued_server_busy());
			expect(queuedLabel({ waiting_for: busy })).not.toContain(busy);
		});
	});

	test("a reason it does not know is kept as sent", async () => {
		await inLocale("pt-BR", () => {
			expect(queuedLabel({ waiting_for: "disk full" })).toBe(
				m.crew_workspace_board_queued_reason({ reason: "disk full" }),
			);
			expect(queuedLabel({ waiting_for: "disk full" })).toContain("disk full");
		});
	});
});
