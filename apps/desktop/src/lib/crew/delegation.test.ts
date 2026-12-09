// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { actionLabel } from "./board/boardText.ts";
import { delegatedByLine, lookupOf, waitingForLine } from "./delegation.ts";
import { normalizeTask } from "./wire.ts";

// The tasks are the real Rust serializer's (`crewmate_tasks_json_contract`): a delegated child, the parent that waits for
// it with `waiting_on: child`, and the owner's card.
const fixture = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../testdata/crew/crewmate_tasks.json"), "utf8"),
);
const task = (id) => normalizeTask(fixture.tasks.find((t) => t.id === id));
const entries = [
	{ crewmate: { id: "crewmate-1", name: "Builder" }, task: task("task-builder") },
	{ crewmate: { id: "crewmate-2", name: "Reviewer" }, task: task("task-review") },
];

describe("delegation on the board and in the chat", () => {
	const lookup = lookupOf(entries);

	test("a delegated task names the crewmate that handed it over", () => {
		expect(delegatedByLine(task("task-review"), lookup)).toBe("Delegated by Builder");
		expect(task("task-review").run.depth).toBe(1);
		expect(task("task-review").run.budget.usd).toBe(1.5);
	});

	test("a task that delegated with wait says who it waits for, and a stranger task says nothing", () => {
		expect(waitingForLine(task("task-builder"), lookup)).toBe("Waiting for Reviewer");
		expect(waitingForLine(task("task-builder"), lookupOf([]))).toBe("Waiting for a delegated task");
		expect(waitingForLine(task("task-review"), lookup)).toBeUndefined();
		expect(delegatedByLine(task("task-builder"), lookup)).toBeUndefined();
		// An approval wait is not a delegation wait.
		expect(waitingForLine(task("task-held"), lookup)).toBeUndefined();
	});

	test("a parent this client has not loaded says nothing instead of a bare id", () => {
		expect(delegatedByLine(task("task-review"), lookupOf([]))).toBeUndefined();
		expect(delegatedByLine(task("task-review"), lookupOf([], [{ id: "crewmate-1", name: "Ana" }]))).toBe(
			"Delegated by Ana",
		);
	});

	test("the held delegation is a card the owner answers: the board says who wants to delegate", () => {
		const card = task("task-held-delegation");
		expect(card.action.kind).toBe("delegation");
		expect(actionLabel({ task: card, crewmate: { name: "Reviewer" } })).toBe("Builder wants to delegate");
	});
});
