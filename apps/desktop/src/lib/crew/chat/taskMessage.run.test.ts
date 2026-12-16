// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// The thread shows a task's tool rows (N2, #696) and its review (W4) only when it should: the review of a task that is
// still running or parked on a card is not shown (a person reviews what settled). The real `TaskMessage`, the real
// Rust `Task` of a finished run with a review, and the real run events of a terminal task.
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../../testdata/crew", name), "utf8"));
const finished = fixture("crewmate_task_review.json");
const terminal = fixture("crew_run_terminal.json");

// Reduced motion: the thread's pop-in transitions are instant, so unmounting a row never aborts a running animation.
// Through the module, not `matchMedia`: `crew/motion.ts` reads the media query once when it is first imported, and a file
// that ran before this one (CrewSidebar.test.ts) had already imported it (#1190).
const motion = await import("#lib/crew/motion.ts");
const instant = (transition) => (node, params) => ({ ...transition(node, params), delay: 0, duration: 0 });
await mockModule("#lib/crew/motion.ts", () => ({
	...motion,
	reducedMotion: true,
	msgIn: instant(motion.msgIn),
	msgOut: instant(motion.msgOut),
	embedIn: instant(motion.embedIn),
	collapseOut: instant(motion.collapseOut),
	rowIn: instant(motion.rowIn),
	optionIn: instant(motion.optionIn),
}));

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();

const { flushSync, mount, unmount } = await import("svelte");
const { default: TaskMessage } = await import("./TaskMessage.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { applyRun, parseRunLine } = await import("#lib/crew/runEvents.ts");
const { applyChunk, parseTextChunk } = await import("#lib/crew/streamText.ts");
const { normalizeTask } = await import("#lib/crew/wire.ts");
const { settledReview } = await import("./taskReview.ts");

let done: (() => void) | undefined;
function close() {
	done?.();
	done = undefined;
}
afterEach(() => {
	close();
	crew.runs = {};
	crew.texts = {};
});

function show(task) {
	const target = document.createElement("div");
	document.body.append(target);
	const crewmate = { id: "crewmate-1", name: "Pat", role: "r", agent: "claude", state: "idle", queued: 0 };
	const app = flushSync(() =>
		mount(TaskMessage, {
			target,
			props: {
				task,
				crewmate,
				hostKey: "",
				chat: new ChatState(),
				groupStart: true,
				now: Date.now(),
				onterminal() {},
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}

describe("the review card", () => {
	test("is shown once the task is done, failed or cancelled", () => {
		const base = normalizeTask(finished);
		for (const state of ["done", "failed", "cancelled"]) {
			const t = show({ ...base, state });
			expect(t.querySelector("section[aria-label='Review']"), state).not.toBeNull();
			close();
		}
	});

	test("is not shown while the task runs, waits or is queued, even when it carries one", () => {
		const base = normalizeTask(finished);
		expect(base.review).toBeTruthy();
		for (const state of ["running", "queued", "waiting_action"]) {
			const t = show({ ...base, state });
			expect(t.textContent, state).not.toContain("Gate failed");
			expect(t.querySelector("section[aria-label='Review']"), state).toBeNull();
			close();
		}
		expect(settledReview({ ...base, state: "running" })).toBeUndefined();
		expect(settledReview({ ...base, state: "done" })).toBe(base.review);
	});
});

describe("tool rows in the thread", () => {
	const settledRun = () => {
		let state;
		for (const raw of terminal) state = applyRun(state, parseRunLine(raw)).state;
		return state;
	};

	test("a running task with run events shows its rows, else its steps as before", () => {
		const base = {
			...normalizeTask(finished),
			id: "task-1",
			state: "running",
			steps: [{ ts: 1, text: "Bash ls" }],
		};
		let t = show(base);
		expect(t.querySelector("section[aria-label='Tool calls']")).toBeNull();
		close();
		crew.runs = { "task-1": settledRun() };
		t = show(base);
		const rows = [...t.querySelectorAll("section[aria-label='Tool calls'] li")];
		expect(rows.map((li) => li.dataset.status)).toEqual(["ok", "failed"]);
	});

	test("a finished task folds them under one line, which opens them; the reply leads", () => {
		const base = { ...normalizeTask(finished), id: "task-1", state: "done", result: "all green", steps: [] };
		crew.runs = { "task-1": settledRun() };
		const t = show(base);
		expect(t.querySelector("section[aria-label='Tool calls']")).toBeNull();
		const head = t.querySelector(".worked button.head");
		expect(head.textContent).toContain("Worked");
		expect(head.textContent).toContain("2 steps");
		expect(
			t.querySelector(".md-result").compareDocumentPosition(head) & Node.DOCUMENT_POSITION_FOLLOWING,
		).toBeTruthy();
		head.click();
		flushSync();
		expect(
			[...t.querySelectorAll("section[aria-label='Tool calls'] li")].map((li) => li.dataset.status),
		).toEqual(["ok", "failed"]);
	});

	test("an older server's steps fold the same way", () => {
		const base = {
			...normalizeTask(finished),
			id: "task-1",
			state: "done",
			steps: [{ ts: 1, text: "Bash ls" }],
		};
		const t = show(base);
		expect(t.querySelector(".worked button.head").textContent).toContain("1 step");
	});
});

describe("the reply while it is written (R12)", () => {
	const chunks = fixture("crew_text_chunks.json");

	test("a running task shows what hostd has streamed of its reply as markdown, and a settled one shows its reply instead", () => {
		const base = { ...normalizeTask(finished), id: "task-1", steps: [] };
		let state;
		for (const raw of chunks.slice(0, 2)) state = applyChunk(state, parseTextChunk(raw)).state;
		crew.texts = { "task-1": state };
		let t = show({ ...base, state: "running" });
		const live = t.querySelector(".stream-md");
		expect(live?.textContent.trim()).toBe("Looking at the failing tests,");
		expect(live.classList.contains("open")).toBe(true);
		close();
		// Nothing heard yet: no bubble.
		crew.texts = {};
		t = show({ ...base, state: "running" });
		expect(t.querySelector(".stream-md")).toBeNull();
		close();
		// Settled: the task's own reply, never the streamed text.
		crew.texts = { "task-1": state };
		t = show({ ...base, state: "done" });
		expect(t.querySelector(".stream-md")).toBeNull();
	});
});
