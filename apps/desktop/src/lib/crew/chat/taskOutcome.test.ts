// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { failureOf, finishedSteps, taskHasTerminal, workedMs } from "./taskOutcome.ts";

// Written by hostd's `engine_error_codes_fixture_is_every_code`: every code an engine failure can carry.
const ENGINE_CODES: string[] = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/engine_error_codes.json"), "utf8"),
);

describe("what a failed task says", () => {
	test("hostd's own codes are sentences, in words a person acts on", () => {
		expect(failureOf({ error_code: "crew.approval.expired", error: "x" }).title).toContain(
			"no one answered in time",
		);
		expect(failureOf({ error_code: "crew.approval.session_gone", error: "x" }).title).toContain(
			"session could not be found",
		);
		expect(failureOf({ error_code: "crew.card.expired", error: "x" }).title).toContain(
			"started by an automation",
		);
		// A budget stop keeps its own wording.
		expect(failureOf({ error_code: "crew.budget.stopped", error: "stopped" }).title).toBe(
			"Stopped from its budget card.",
		);
	});

	test("every engine failure hostd can name is a sentence of its own, with what the engine said behind it", () => {
		expect(ENGINE_CODES.length).toBeGreaterThan(0);
		const said = "HTTP 402 credit balance is too low (anthropic, claude-sonnet)";
		const sentences = new Set<string>();
		for (const code of ENGINE_CODES) {
			const bare = failureOf({ error_code: code, error: "" });
			expect(bare.title, code).not.toBe("Failed");
			sentences.add(bare.title);
			// The time limit is hostd's own doing: its English words add nothing to the sentence.
			if (code === "crew.engine.timeout") {
				expect(failureOf({ error_code: code, error: "omp: timed out after 2 h" })).toEqual(bare);
				continue;
			}
			// The provider's own words stay: they name the model, the provider, the status.
			expect(failureOf({ error_code: code, error: said }), code).toEqual({ title: bare.title, detail: said });
		}
		expect(sentences.size, "one sentence per code").toBe(ENGINE_CODES.length);
		expect(failureOf({ error_code: "crew.engine.billing", error: "" }).title).toContain("out of credit");
	});

	test("an error without a code is the detail, cut when it is a wall, and none is one plain word", () => {
		expect(failureOf({ error: " engine exited with 1 " })).toEqual({
			title: "Failed",
			detail: "engine exited with 1",
		});
		const wall = failureOf({ error: "e".repeat(900) }).detail;
		expect(wall.length).toBe(401);
		expect(wall.endsWith("…")).toBe(true);
		expect(failureOf({})).toEqual({ title: "Failed" });
	});
});

describe("what finished before it stopped", () => {
	const row = (status) => ({ kind: "tool", status });
	test("counts the calls that ended well; an older server's steps are the count it has", () => {
		expect(finishedSteps({ items: [row("ok"), row("failed"), row("running"), row("ok")] }, [])).toBe(2);
		expect(finishedSteps(undefined, [1, 2, 3])).toBe(3);
		expect(finishedSteps({ items: [] }, undefined)).toBe(0);
	});
});

describe("how long it worked", () => {
	test("is what the engine reported, else from start to end, else unknown", () => {
		expect(workedMs({ usage: { duration_ms: 5000 }, started_at: 1, finished_at: 99_999 })).toBe(5000);
		expect(workedMs({ started_at: 1000, finished_at: 4000 })).toBe(3000);
		expect(workedMs({ started_at: 1000 })).toBeUndefined();
	});
});

describe("the terminal of a task", () => {
	const ada = { name: "Ada" };
	test("only a task running in a terminal has one: not a headless engine, not a task that ended or has not started", () => {
		const running = { state: "running", pane: "crew:c1:t1" };
		expect(taskHasTerminal(ada, running)).toBe(true);
		expect(taskHasTerminal({ ...ada, engine: { kind: "claude" } }, running)).toBe(false);
		expect(taskHasTerminal(ada, { ...running, state: "done" })).toBe(false);
		expect(taskHasTerminal(ada, { state: "running" })).toBe(false);
	});
});
