// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, test, expect } from "bun:test";
import { roleTag, previewIcon, groupTasks, unreadDividerIndex, hasRunningLiveAsk } from "./crewLogic.ts";

describe("roleTag", () => {
	test("extracts token before colon", () => {
		expect(roleTag("Engineer: do code review")).toBe("Engineer");
	});

	test("extracts multi-word before colon if ≤20 chars", () => {
		expect(roleTag("Head of Growth: analyze")).toBe("Head of Growth");
	});

	test("PascalCase single word no colon", () => {
		expect(roleTag("DevOps")).toBe("DevOps");
	});

	test("long role with no colon and no PascalCase first word", () => {
		expect(roleTag("You are a helpful crewmate")).toBe("");
	});

	test("empty string", () => {
		expect(roleTag("")).toBe("");
	});

	test("colon but token too long (>20 chars) falls back to first word check", () => {
		// "ThisIsAVeryLongRoleNameHere" is 26 chars before colon, >20; first word same, >15 → ""
		expect(roleTag("ThisIsAVeryLongRoleNameHere: something")).toBe("");
	});

	test("AllCaps single word ≤15 chars returned", () => {
		expect(roleTag("CEO")).toBe("CEO");
	});
});

describe("previewIcon", () => {
	test("needs_you state returns 'needs_you'", () => {
		expect(previewIcon(undefined, "needs_you")).toBe("needs_you");
	});

	test("last done returns 'done'", () => {
		expect(previewIcon({ state: "done", ts: 1 }, "idle")).toBe("done");
	});

	test("last failed returns 'failed'", () => {
		expect(previewIcon({ state: "failed", ts: 1 }, "idle")).toBe("failed");
	});

	test("working state returns empty string", () => {
		expect(previewIcon(undefined, "working")).toBe("");
	});

	test("no last, no state returns empty string", () => {
		expect(previewIcon()).toBe("");
	});

	test("needs_you takes priority over last.state", () => {
		expect(previewIcon({ state: "done", ts: 1 }, "needs_you")).toBe("needs_you");
	});
});

describe("groupTasks", () => {
	const base = { id: "", source: "desktop" as const, prompt: "", state: "done" as const };

	test("empty array → empty result", () => {
		expect(groupTasks([])).toEqual([]);
	});

	test("single task → groupStart true", () => {
		const tasks = [{ ...base, id: "1", ts: 1000 }];
		const result = groupTasks(tasks);
		expect(result).toHaveLength(1);
		expect(result[0].groupStart).toBe(true);
	});

	test("two tasks <7min apart → second groupStart false", () => {
		const tasks = [
			{ ...base, id: "1", ts: 0 },
			{ ...base, id: "2", ts: 5 * 60 * 1000 },
		];
		const result = groupTasks(tasks);
		expect(result[0].groupStart).toBe(true);
		expect(result[1].groupStart).toBe(false);
	});

	test("two tasks >7min apart → second groupStart true", () => {
		const tasks = [
			{ ...base, id: "1", ts: 0 },
			{ ...base, id: "2", ts: 8 * 60 * 1000 },
		];
		const result = groupTasks(tasks);
		expect(result[0].groupStart).toBe(true);
		expect(result[1].groupStart).toBe(true);
	});

	test("exactly 7min gap → second groupStart false (not strictly greater)", () => {
		const tasks = [
			{ ...base, id: "1", ts: 0 },
			{ ...base, id: "2", ts: 7 * 60 * 1000 },
		];
		const result = groupTasks(tasks);
		expect(result[1].groupStart).toBe(false);
	});

	test("preserves task references", () => {
		const t = { ...base, id: "x", ts: 100 };
		const result = groupTasks([t]);
		expect(result[0].task).toBe(t);
	});
});

describe("the New divider of a chat", () => {
	const base = { id: "", source: "desktop" as const, prompt: "", state: "done" as const };
	const tasks = [
		{ ...base, id: "1", ts: 100_000 },
		{ ...base, id: "2", ts: 200_000 },
		{ ...base, id: "3", ts: 300_000 },
	];

	test("sits above the first task that was unread when the chat opened", () => {
		expect(unreadDividerIndex(tasks, { seen: 50_000, upTo: 300_000 })).toBe(0);
		expect(unreadDividerIndex(tasks, { seen: 150_000, upTo: 300_000 })).toBe(1);
	});

	test("a task sent while the chat is open is not new: the divider stays off when nothing was unread", () => {
		// Opened with everything read (seen = upTo = 200 000), then task 3 was sent from this chat.
		expect(unreadDividerIndex(tasks, { seen: 200_000, upTo: 200_000 })).toBe(-1);
		// Opened with task 2 unread: task 3, sent afterwards, does not move the divider.
		expect(unreadDividerIndex(tasks, { seen: 100_000, upTo: 200_000 })).toBe(1);
	});

	test("a reply that finished while the chat was closed counts by when it finished, not when its task began", () => {
		// The task was sent at 100 000 (read then: seen = 100 000) and answered at 400 000, while the chat was closed.
		const sent = [{ ...tasks[0], ts: 100_000, finished_at: 400_000 }];
		expect(unreadDividerIndex(sent, { seen: 100_000, upTo: 400_000 })).toBe(0);
		// One that finished before the last visit stays read.
		expect(unreadDividerIndex(sent, { seen: 400_000, upTo: 400_000 })).toBe(-1);
	});

	test("none for a crewmate never opened before, for no mark, and for no tasks", () => {
		expect(unreadDividerIndex(tasks, { seen: 0, upTo: 300_000 })).toBe(-1);
		expect(unreadDividerIndex(tasks, null)).toBe(-1);
		expect(unreadDividerIndex([], { seen: 1, upTo: 300_000 })).toBe(-1);
	});
});

describe("hasRunningLiveAsk", () => {
	const base = { id: "", source: "desktop" as const, prompt: "", state: "running" as const };
	const liveAsk = { id: "ask-1", question: "Which env?", options: [{ key: "a", title: "A" }] };

	test("true when the newest task is running with an unanswered ask that allows free text", () => {
		expect(hasRunningLiveAsk([{ ...base, id: "t", ask: { ...liveAsk, allow_text: true } }])).toBe(true);
	});

	test("true when allow_text is absent (default is free-text allowed)", () => {
		expect(hasRunningLiveAsk([{ ...base, id: "t", ask: liveAsk }])).toBe(true);
	});

	test("false when allow_text is false — typing in the composer is not the answer path", () => {
		expect(hasRunningLiveAsk([{ ...base, id: "t", ask: { ...liveAsk, allow_text: false } }])).toBe(false);
	});

	test("false when the ask is already answered", () => {
		const answered = { ...liveAsk, answered: { kind: "key" as const, value: "a" } };
		expect(hasRunningLiveAsk([{ ...base, id: "t", ask: answered }])).toBe(false);
	});

	test("false when the task has no ask", () => {
		expect(hasRunningLiveAsk([{ ...base, id: "t" }])).toBe(false);
	});

	test("false when the task is not running (done, waiting_action, etc.)", () => {
		expect(hasRunningLiveAsk([{ ...base, id: "t", state: "done", ask: liveAsk }])).toBe(false);
		expect(hasRunningLiveAsk([{ ...base, id: "t", state: "waiting_action", ask: liveAsk }])).toBe(false);
	});

	test("false with no tasks", () => {
		expect(hasRunningLiveAsk([])).toBe(false);
	});

	test("only the newest task (index 0) matters — a live ask buried below a done task does not trigger it", () => {
		const done = { ...base, id: "newer", state: "done" as const };
		const asking = { ...base, id: "older", ask: liveAsk };
		expect(hasRunningLiveAsk([done, asking])).toBe(false);
	});
});
