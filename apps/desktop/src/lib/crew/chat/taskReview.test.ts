// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// The review of a finished task (W4): the real `TaskReview` component over the real Rust `Task` of a finished run
// (`testdata/crew/crewmate_task_review.json`, written by `crew::tests::devenv`, never by hand).
const task = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/crewmate_task_review.json"), "utf8"),
);

// The review of a task whose profile names a gate the agent never ran (the Rust serializer's, too).
const notRun = JSON.parse(
	readFileSync(
		join(import.meta.dir, "../../../../../../testdata/crew/crewmate_task_review_gate_not_run.json"),
		"utf8",
	),
);

// The review of a task that ended while its gate was still running, and the same task once hostd filled the result in
// (the Rust serializer's: `crew::tests::devenv`).
const gateRunning = JSON.parse(
	readFileSync(
		join(import.meta.dir, "../../../../../../testdata/crew/crewmate_task_review_gate_running.json"),
		"utf8",
	),
);
const gateFilled = JSON.parse(
	readFileSync(
		join(import.meta.dir, "../../../../../../testdata/crew/crewmate_task_review_gate_filled.json"),
		"utf8",
	),
);

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { flushSync, mount, unmount } = await import("svelte");
const { default: TaskReview } = await import("./TaskReview.svelte");
const { gateVerdict, hiddenFiles, lines } = await import("./taskReview.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

function show(review) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(TaskReview, {
			target,
			props: { review, taskId: task.id, crewmateId: "crewmate-review", hostKey: "" },
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}

describe("TaskReview", () => {
	test("the fixture is a finished task with a review", () => {
		expect(task.state).toBe("done");
		expect(task.review.gate.exit_code).toBe(3);
	});

	test("shows the gate's exit code, the pull request, the profile change, the captures and the files", () => {
		const t = show(task.review);
		const text = t.textContent;
		expect(text).toContain("Gate failed (exit 3)");
		expect(text).toContain(task.review.gate.command);
		expect(t.querySelector("a")?.getAttribute("href")).toBe(task.review.pr_url);
		expect(text).toContain("Changes .atlas/crew.yaml (gate)");
		expect(text).toContain("review that change first");
		expect(text).toContain("2 captures");
		expect(text).toContain("3 files changed");
		expect(text).toContain("+3 \u22121");
		for (const f of task.review.files) expect(text).toContain(f.path);
	});

	test("a gate the profile names and the agent never ran says so, not nothing", () => {
		expect(notRun.review.gate.ran).toBe(false);
		const t = show(notRun.review);
		expect(t.textContent).toContain("Gate not run");
		expect(t.textContent).toContain(notRun.review.gate.command);
		expect(t.textContent).not.toContain("Gate passed");
		expect(t.textContent).not.toContain("Gate failed");
	});

	test("a profile with no gate has no gate line", () => {
		const t = show({
			files_total: 1,
			additions: 1,
			deletions: 0,
			files: [{ path: "a", additions: 1, deletions: 0 }],
		});
		expect(t.textContent).not.toContain("Gate");
	});

	test("a passing gate and nothing else says only that", () => {
		const t = show({
			files_total: 0,
			additions: 0,
			deletions: 0,
			gate: { ran: true, command: "bun run check", exit_code: 0, ran_at: 1, heavy: true },
		});
		expect(t.textContent).toContain("Gate passed");
		expect(t.querySelector("details")).toBeNull();
		expect(t.querySelector("[role=note]")).toBeNull();
	});

	// #992: a task that ended while its gate ran says so, and is updated when the run ends. Both are the real Rust task.
	test("a task that ended while its gate runs says 'Gate running', then shows the result hostd filled in", () => {
		expect(gateRunning.state).toBe("done");
		expect(gateRunning.review.gate.running).toBe(true);
		const t = show(gateRunning.review);
		expect(t.textContent).toContain("Gate running");
		expect(t.textContent).not.toContain("Gate passed");
		expect(t.textContent).not.toContain("Gate failed");
		expect(t.textContent).not.toContain("without an exit code");
		expect(gateFilled.review.gate.running).toBeUndefined();
		const filled = show(gateFilled.review);
		expect(filled.textContent).toContain("Gate failed (exit 3)");
		expect(filled.textContent).not.toContain("Gate running");
	});

	test("a gate that ran out of memory shows the server's sentence, not an exit code", () => {
		const t = show({
			files_total: 0,
			additions: 0,
			deletions: 0,
			gate: {
				ran: true,
				command: "cargo clippy",
				exit_code: 137,
				ran_at: 1,
				heavy: true,
				error: "the gate ran out of memory (cap 5 GiB); raise heavy_memory_max",
			},
		});
		expect(t.textContent).toContain("the gate ran out of memory (cap 5 GiB)");
		expect(t.textContent).not.toContain("exit 137");
	});
});

describe("review helpers", () => {
	test("a signal has no exit code", () => {
		expect(gateVerdict({ ran: true, command: "x", exit_code: null, ran_at: 1, heavy: true })).toEqual({
			kind: "ended",
		});
		expect(gateVerdict({ ran: false, command: "x" })).toEqual({ kind: "not_run" });
		expect(gateVerdict({ ran: true, command: "x", exit_code: 2, ran_at: 1, heavy: true })).toEqual({
			kind: "failed",
			code: 2,
		});
	});
	test("lines and the files a long list leaves out", () => {
		expect(lines(4, 0)).toBe("+4 \u22120");
		expect(
			hiddenFiles({ files_total: 130, additions: 0, deletions: 0, files: new Array(100).fill({}) }),
		).toBe(30);
	});
});
