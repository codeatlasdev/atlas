// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// A crewmate's live work in the thread, against the real `TaskMessage`, the real store and the payloads hostd's own tests
// wrote (testdata/crew): the question it asks while it runs (`task.ask`, `crewmate_answer`), the working line from what it
// really waits on, one ordered timeline, the result and failure cards, the calls held for you and answered, the menu.
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../../testdata/crew", name), "utf8"));
const askFx = fixture("crewmate_task_ask.json");
const question = fixture("crew_run_question.json");
const terminal = fixture("crew_run_terminal.json");
const approvals = fixture("crew_run_approval.json");
const chunks = fixture("crew_text_chunks.json");
const answeredByFx = fixture("approval_done_answered_by.json");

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

// The label of the working line slides in with a real 260 ms transition: unmounting a test mid-slide would abort it.
const svelteTransition = await import("svelte/transition");
await mockModule("svelte/transition", () => ({
	...svelteTransition,
	fly: instant(svelteTransition.fly),
}));

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let answerFails = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a?.cmd, args: a?.args });
		if (a?.cmd === "crewmate_answer" && answerFails) throw new Error("ask is not waiting for an answer");
		return a?.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Avatar", "TextField");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: TaskMessage } = await import("./TaskMessage.svelte");
const { default: Harness } = await import("../../../../test/TaskMessageHarness.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { applyRun, parseRunLine } = await import("#lib/crew/runEvents.ts");
const { applyChunk, parseTextChunk } = await import("#lib/crew/streamText.ts");
const { normalizeTask } = await import("#lib/crew/wire.ts");

const T0 = 1_700_000_000_000;
let done: (() => void) | undefined;
const close = () => (done?.(), (done = undefined));
const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
const runOf = (lines) => lines.reduce((s, raw) => applyRun(s, parseRunLine(raw)).state, undefined);
const textOf = (list) => list.reduce((s, c) => applyChunk(s, parseTextChunk(c)).state, undefined);
const button = (t, text) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.replace(/\s+/g, " ").trim().includes(text));

let chat;
let crewmate;
function show(task, extra = {}, component = TaskMessage) {
	const target = document.createElement("div");
	target.className = "chat-col";
	document.body.append(target);
	const app = flushSync(() =>
		mount(component, {
			target,
			props: {
				task,
				crewmate,
				hostKey: "",
				chat,
				groupStart: true,
				now: T0 + 12_000,
				onterminal() {},
				...extra,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	target.app = app;
	return target;
}
const asking = () => normalizeTask(askFx.tasks[0]);

beforeEach(() => {
	calls.length = 0;
	answerFails = false;
	chat = new ChatState();
	crewmate = { id: "crewmate-fixture", name: "Pat", role: "r", agent: "claude", state: "working", queued: 0 };
	crew.selected = { hostKey: "", crewmateId: "crewmate-fixture" };
	crew.runs = {};
	crew.texts = {};
});
afterEach(close);

describe("the crewmate's own question (AGUI F1)", () => {
	test("a running task with `ask` shows it as the crewmate asking, with its options and a way to type", () => {
		const t = show(asking());
		expect(t.querySelector("[role=group]").getAttribute("aria-label")).toBe("Question from Pat");
		expect(t.querySelector(".ask-question").textContent).toContain("Deploy to which environment?");
		expect(
			[...t.querySelectorAll(".ask-option")].map((b) => b.textContent.replace(/\s+/g, " ").trim()),
		).toEqual(["A Staging safe", "B Production", "C Other…"]);
		// It says what it is doing: waiting for you, not working.
		expect(t.textContent).toContain("Has a question for you");
		expect(t.querySelector(".crewmate-typing").classList.contains("paused")).toBe(true);
	});

	test("an option answers with its key through crewmate_answer, and the pair stays in the thread", async () => {
		const t = show(asking());
		button(t, "Staging").click();
		await until(() => calls.some((c) => c.cmd === "crewmate_answer"), "the answer is sent");
		expect(calls.find((c) => c.cmd === "crewmate_answer").args).toMatchObject({
			id: "crewmate-fixture",
			ask_id: "ask-fixture-1",
			key: "stg",
		});
		await settle();
		// The card is gone; the question and the pick are two messages of the conversation.
		expect(t.querySelector(".ask-card")).toBeNull();
		expect(t.querySelector(".ask-pair .bubble.in").textContent).toBe("Deploy to which environment?");
		// The words of each bubble, exactly: a request's bubble folds, so its text is in `.fold-body` (the bubble also holds
		// the fold's "Show more" once it is tall).
		const mine = [...t.querySelectorAll(".msg-out .bubble.out")].map(
			(b) => (b.querySelector(".fold-body") ?? b).textContent,
		);
		expect(mine).toEqual(["pick a deploy target", "Staging"]);
	});

	test("typed text answers with `text`, not a key", async () => {
		const t = show(asking());
		button(t, "Other…").click();
		await settle();
		const field = t.querySelector(".other-input input");
		field.value = "the canary";
		field.dispatchEvent(new Event("input", { bubbles: true }));
		field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
		await until(() => calls.some((c) => c.cmd === "crewmate_answer"), "the answer is sent");
		const args = calls.find((c) => c.cmd === "crewmate_answer").args;
		expect(args.text).toBe("the canary");
		expect(args.key).toBeUndefined();
	});

	test("an agent that said no free text gets no Other…", () => {
		const t = show({ ...asking(), ask: { ...asking().ask, allow_text: false } });
		expect(button(t, "Other…")).toBeUndefined();
	});

	test("a refused answer keeps the card for another try", async () => {
		answerFails = true;
		const t = show(asking());
		button(t, "Production").click();
		await until(() => calls.some((c) => c.cmd === "crewmate_answer"), "the answer is sent");
		await settle();
		expect(t.querySelector(".ask-card")).not.toBeNull();
		expect(t.querySelector(".ask-pair")).toBeNull();
	});

	test("what hostd recorded as the answer stays too, in a task that went on and finished", () => {
		const answered = {
			...asking(),
			state: "done",
			result: "deployed",
			ask: { ...asking().ask, answered: { kind: "key", value: "prod" } },
		};
		const t = show(answered);
		expect(t.querySelector(".ask-card")).toBeNull();
		expect(t.querySelector(".ask-pair .bubble.in").textContent).toBe("Deploy to which environment?");
		expect([...t.querySelectorAll(".msg-out .bubble.out")].map((b) => b.textContent)).toContain("Production");
	});
});

describe("the honest working line (AGUI F2)", () => {
	const running = () => ({ ...asking(), ask: undefined, run: {}, steps: [] });
	const label = (t) => t.querySelector(".crewmate-typing .shimmer")?.textContent;

	test("a task the run events say waits on a question says so, and is paused", () => {
		crew.runs = { "task-asking": runOf(question.slice(0, 2)) };
		const t = show(running());
		expect(label(t)).toBe("Has a question for you");
		expect(t.querySelector(".crewmate-typing").classList.contains("paused")).toBe(true);
	});

	test("once it runs again with nothing in flight it is one honest word, never a clock's idle words", () => {
		crew.runs = { "task-asking": runOf(question) };
		for (const now of [T0 + 5_000, T0 + 47_000, T0 + 300_000]) {
			const t = show(running(), { now });
			expect(label(t)).toBe("Thinking");
			expect(t.querySelector(".crewmate-typing").classList.contains("paused")).toBe(false);
			close();
		}
	});

	test("the tool it is in the middle of is in plain words and ticks its own clock", () => {
		// The terminal fixture's first call started at 1_700_000_000_000 and has not ended yet.
		crew.runs = { "task-asking": runOf(terminal.slice(0, 2)) };
		const t = show(running(), { now: T0 + 12_000 });
		expect(label(t)).toBe("Running the tests");
		expect(t.querySelector(".crewmate-typing .detail").textContent).toBe("· 12s");
		close();
		const later = show(running(), { now: T0 + 75_000 });
		expect(later.querySelector(".crewmate-typing .detail").textContent).toBe("· 1m");
	});

	test("a call held for you shows before its prompt arrives, then the prompt takes over", () => {
		crew.runs = { "task-asking": runOf(approvals.slice(0, 2)) };
		const t = show(running());
		expect(label(t)).toBe("Waiting for your OK to run Bash");
		expect(t.querySelector(".msg-meta.held").textContent).toContain("Waiting for your OK to run Bash");
		expect(t.querySelector(".approval-bubble")).toBeNull();
		close();
		crewmate = {
			...crewmate,
			running_task: { id: "task-asking", pane: "p" },
			pending_approval: {
				req: "req-1",
				pane_key: "crew:crewmate-fixture:task-asking",
				tool_name: "Bash",
				tool_input: { command: "ls" },
			},
		};
		const prompt = show(running());
		expect(prompt.querySelector(".approval-bubble")).not.toBeNull();
		expect(prompt.querySelector(".msg-meta.held")).toBeNull();
		expect(label(prompt)).toBe("Waiting for your OK to run Bash");
	});

	// Reported on #1364: after the owner answered himself the thread said "Allowed Bash" and, next to it, "Waiting for your
	// OK to run Bash": the crewmate record still carried the pending approval a round trip after the run said it was decided.
	test("a call the run says was decided is not waited on any more, whatever the crewmate record still holds", () => {
		crew.runs = { "task-asking": runOf(approvals.slice(0, 3)) };
		crewmate = {
			...crewmate,
			running_task: { id: "task-asking", pane: "p" },
			pending_approval: {
				req: "req-1",
				pane_key: "crew:crewmate-fixture:task-asking",
				tool_name: "Bash",
				tool_input: { command: "ls" },
			},
		};
		const t = show(running());
		expect([...t.querySelectorAll(".approval-row")].map((r) => r.textContent)).toEqual([
			expect.stringContaining("Allowed Bash"),
		]);
		expect(label(t)).not.toContain("Waiting for your OK");
		expect(t.textContent).not.toContain("Waiting for your OK");
	});

	test("a call answered from this view keeps its card saying so and is not waited on", async () => {
		crewmate = {
			...crewmate,
			running_task: { id: "task-asking", pane: "p" },
			pending_approval: {
				req: "req-7",
				pane_key: "crew:crewmate-fixture:task-asking",
				tool_name: "Bash",
				tool_input: { command: "ls" },
			},
		};
		const t = show(running(), {}, Harness);
		await settle();
		expect(label(t)).toBe("Waiting for your OK to run Bash");
		chat.answeredReqs = { "req-7": { allow: true, scope: "once", at: T0 } };
		await settle();
		expect(t.querySelector(".approval-answered")).not.toBeNull();
		expect(label(t) ?? "").not.toContain("Waiting for your OK");
	});

	test("the calls answered stay in the thread as their own rows: what, when, by whom", () => {
		crew.runs = { "task-asking": runOf(approvals) };
		const t = show(running());
		const rows = [...t.querySelectorAll(".approval-row")];
		expect(rows.map((r) => r.dataset.decision)).toEqual(["allow", "deny"]);
		expect(rows[0].textContent).toContain("Allowed Bash");
		expect(rows[0].textContent).toContain("by you");
		expect(rows[0].textContent).toMatch(/\d{2}:\d{2}/);
		expect(rows[1].textContent).toContain("Denied Bash");
	});

	// #1316: the call was held BEFORE the chat opened and another member answers it (hostd's `agent_approval_done` with
	// `answered_by`, the payload of testdata/crew): whichever of the three ways the rest of the state follows, the thread says
	// who answered, when, from where and what: "Answered by Ana · 12:00 · Telegram · Allowed".
	describe("a call held before the chat opened, answered by another member", () => {
		const held = {
			req: "req-1",
			pane_key: "crew:crewmate-fixture:task-asking",
			tool_name: "Bash",
			tool_input: { command: "ls" },
		};
		const answeredLines = (t) =>
			[...t.querySelectorAll(".approval-answered, .approval-row")]
				.filter((r) => !r.parentElement.closest(".approval-row"))
				.map((r) => r.textContent.replace(/\s+/g, " ").trim());
		beforeEach(() => {
			crew.settledBy = {};
			crewmate = { ...crewmate, running_task: { id: "task-asking", pane: "p" }, pending_approval: held };
		});
		afterEach(() => {
			crew.settledBy = {};
		});

		test("the crewmate record still holds the call: the prompt becomes the answered line", async () => {
			const t = show(running(), {}, Harness);
			await settle();
			expect(t.querySelector(".approval-bubble")).not.toBeNull();
			await crew["onHostEvent"](answeredByFx);
			await settle();
			expect(answeredLines(t)).toEqual([expect.stringMatching(/^Answered by Ana · .+ · Telegram · Allowed/)]);
			expect(t.querySelector(".approval-bubble button")).toBeNull();
		});

		test("the run says it is decided: the row names the person and the device", async () => {
			crew.runs = { "task-asking": runOf(approvals.slice(0, 3)) };
			const t = show(running(), {}, Harness);
			await settle();
			await crew["onHostEvent"](answeredByFx);
			await settle();
			expect(answeredLines(t)).toEqual([
				expect.stringMatching(/^Answered by Ana · .+ · Telegram · Allowed · Bash$/),
			]);
		});

		// hostd sends `agent_approval_done` before the run's `approval_resolved`: for that moment the thread said "answered by Ana"
		// and "Waiting for your OK" together.
		test("the run still says held when the answer arrives: the thread does not also wait for an OK", async () => {
			crew.runs = { "task-asking": runOf(approvals.slice(0, 2)) };
			const t = show(running(), {}, Harness);
			await settle();
			expect(t.textContent).toContain("Waiting for your OK to run Bash");
			t.app.setCrewmate({ ...crewmate, pending_approval: undefined });
			await crew["onHostEvent"](answeredByFx);
			await settle();
			expect(t.textContent).not.toContain("Waiting for your OK");
			expect(t.textContent).toMatch(/Answered by Ana · .+ · Telegram · Allowed/);
		});

		test("the crewmate record let go of the call and no run events came: the row stays", async () => {
			const t = show(running(), {}, Harness);
			await settle();
			t.app.setCrewmate({ ...crewmate, pending_approval: undefined });
			await crew["onHostEvent"](answeredByFx);
			await settle();
			expect(answeredLines(t)).toEqual([
				expect.stringMatching(/^Answered by Ana · .+ · Telegram · Allowed · Bash$/),
			]);
		});
	});

	test("an approval answered here on a server without run events stays as a row once its prompt is gone", async () => {
		crewmate = {
			...crewmate,
			running_task: { id: "task-asking", pane: "p" },
			pending_approval: {
				req: "req-9",
				pane_key: "crew:crewmate-fixture:task-asking",
				tool_name: "Edit",
				tool_input: { file_path: "a.ts" },
			},
		};
		const t = show(running(), {}, Harness);
		await settle();
		expect(t.querySelector(".approval-bubble")).not.toBeNull();
		chat.answeredReqs = { "req-9": { allow: false, scope: "once", at: T0 } };
		t.app.setCrewmate({ ...crewmate, pending_approval: undefined });
		await settle();
		expect(t.querySelector(".approval-bubble")).toBeNull();
		const row = t.querySelector(".approval-row");
		expect(row.dataset.decision).toBe("deny");
		expect(row.textContent).toContain("Denied Edit");
	});
});

describe("one ordered timeline (AGUI F3)", () => {
	test("rows and messages stand in the order they happened, every message stays, markdown while it is written", () => {
		crew.runs = { "task-asking": runOf(terminal.slice(0, 5)) };
		const first = parseTextChunk(chunks[0]);
		const second = { ...first, message_id: "message-2", after_seq: 5, text: "**Both** ran." };
		crew.texts = { "task-asking": textOf([first, { ...chunks[1] }, second]) };
		const t = show({ ...asking(), ask: undefined, run: {}, steps: [] });
		const body = t.querySelector(".working .msg-in-body");
		const order = [...body.children]
			.filter((c) => c.matches("section.tools, .msg-text"))
			.map((c) => (c.matches("section.tools") ? "tools" : c.textContent.trim()));
		expect(order).toEqual(["tools", "Looking at the failing tests,", "tools", "Both ran."]);
		expect(body.querySelectorAll(".msg-text strong")).toHaveLength(1);
		const bubbles = [...body.querySelectorAll(".stream-md")];
		// Only the newest message is still being written; the one before it ended when the next began.
		expect(bubbles.map((b) => b.classList.contains("open"))).toEqual([false, true]);
	});

	test("the streamed text stays until the settled task replaces it in the same render (AGUI F4)", () => {
		crew.texts = { "task-asking": textOf([chunks[0], chunks[1]]) };
		let t = show({ ...asking(), ask: undefined, run: {}, state: "running" });
		expect(t.querySelector(".stream-md")).not.toBeNull();
		close();
		// The settled task arrives: its reply is there, the streamed bubble is not (and nothing is blank in between).
		t = show({
			...asking(),
			ask: undefined,
			state: "done",
			result: "Looking at the failing tests, all fixed.",
		});
		expect(t.querySelector(".stream-md")).toBeNull();
		expect(t.querySelector(".md-result").textContent).toContain("all fixed");
	});
});

describe("the message being written re-renders once per animation frame", () => {
	test("a burst of chunks between two frames is one render; a finished message renders at once", async () => {
		const frames = [];
		const original = globalThis.requestAnimationFrame;
		globalThis.requestAnimationFrame = (cb) => frames.push(cb);
		try {
			const [c0, c1, c2] = chunks;
			crew.texts = { "task-asking": textOf([c0]) };
			const t = show({ ...asking(), ask: undefined, run: {}, steps: [] });
			const text = () => t.querySelector(".stream-md").textContent.trim();
			expect(text()).toBe("Looking at the");
			// (The crewmate's face asks for frames of its own: only this message's are counted.)
			const before = frames.length;
			// Three more chunks land before the next frame: nothing is drawn yet, then one render has them all.
			crew.texts = { "task-asking": textOf([c0, c1]) };
			flushSync();
			crew.texts = { "task-asking": textOf([c0, c1, c2]) };
			flushSync();
			expect(text()).toBe("Looking at the");
			expect(frames.length - before).toBe(1);
			frames.pop()();
			flushSync();
			expect(text()).toBe("Looking at the failing tests, olá ✓");
			// The message ends: no wait for a frame.
			crew.texts = { "task-asking": textOf(chunks) };
			flushSync();
			expect(t.querySelector(".stream-md").classList.contains("open")).toBe(false);
		} finally {
			globalThis.requestAnimationFrame = original;
		}
	});
});

describe("the result card (competitor #8)", () => {
	const finished = (extra = {}) => ({
		...asking(),
		ask: undefined,
		state: "done",
		result: "Opened https://github.com/o/r/pull/12 for it.",
		started_at: T0,
		finished_at: T0 + 240_000,
		usage: { input_tokens: 1200, output_tokens: 300, cost_usd: 0.0123, model: "sonnet" },
		steps: [],
		...extra,
	});

	test("leads with the reply, then how long it worked and the steps, the tools, the usage and the pull request", () => {
		crew.runs = { "task-asking": runOf(terminal) };
		const t = show(finished());
		const reply = t.querySelector(".md-result");
		const outcome = t.querySelector(".outcome");
		expect(reply.compareDocumentPosition(outcome) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
		expect(outcome.querySelector(".worked .head").textContent).toContain("Worked for 4m · 2 steps");
		expect(outcome.querySelector(".facts").textContent).toContain("Used Bash, Edit");
		expect(outcome.textContent).toContain("$0.0123");
		expect(outcome.textContent).toContain("sonnet");
		const pr = outcome.querySelector("a.pr");
		expect(pr.getAttribute("href")).toBe("https://github.com/o/r/pull/12");
	});

	// Regression (dogfood 2, N3): Follow up used to type "About this task (<first 60 characters, cut mid-word>): " in the box, which was
	// all the next agent knew of the task. Now the box names the task and hostd carries the whole of it.
	test("Follow up marks the next message as continuing this task and keeps what was typed; a finished task is never run again from its card", async () => {
		const composer = document.createElement("textarea");
		composer.setAttribute("data-composer", "task");
		const t = show(finished());
		t.append(composer);
		chat.prompt = "my own words";
		button(t, "Follow up").click();
		await settle();
		expect(chat.followUp).toEqual({ id: "task-asking", label: "pick a deploy target" });
		expect(chat.prompt).toBe("my own words");
		expect(document.activeElement).toBe(composer);
		expect(button(t, "Retry")).toBeUndefined();
		chat.followUp = null;
	});

	test("no pull request link when the result names none", () => {
		const t = show(finished({ result: "done" }));
		expect(t.querySelector("a.pr")).toBeNull();
	});
});

describe("the failure card (competitor #11, AGUI F9)", () => {
	const failed = (extra = {}) => ({
		...asking(),
		ask: undefined,
		state: "failed",
		error: "engine exited with 1",
		steps: [],
		...extra,
	});

	test("one human sentence for a code hostd names, and what finished before it stopped", () => {
		crew.runs = { "task-asking": runOf(terminal) };
		const t = show(failed({ error_code: "crew.approval.expired", error: "approval timed out" }));
		expect(t.querySelector(".bubble.error").textContent).toContain("no one answered in time");
		expect(t.querySelector(".bubble.error").textContent).not.toContain("approval timed out");
		expect(t.querySelector(".outcome .facts").textContent).toBe("1 step finished before it stopped");
	});

	test("an error hostd has no sentence for is shown as it came, and a task that finished nothing says so", () => {
		const t = show(failed());
		expect(t.querySelector(".bubble.error").textContent).toBe("engine exited with 1");
		expect(t.querySelector(".outcome .facts").textContent).toBe("It stopped before its first step finished.");
	});

	test("Retry is a button of the card, not of the hover toolbar; Edit request puts the request back in the box", async () => {
		const retried = [];
		chat.retryTask = async (x) => void retried.push(x.prompt);
		const t = show(failed({ pane: "crew:crewmate-fixture:task-asking" }));
		expect(t.querySelector(".msg-toolbar").contains(button(t, "Retry"))).toBe(false);
		expect(t.querySelector(".outcome").contains(button(t, "Retry"))).toBe(true);
		button(t, "Retry").click();
		expect(retried).toEqual(["pick a deploy target"]);
		button(t, "Edit request").click();
		await settle();
		expect(chat.prompt).toBe("pick a deploy target");
		// The task has ended: its pty is gone, so there is no terminal to open.
		expect(button(t.querySelector(".outcome"), "Open terminal")).toBeUndefined();
	});

	test("no terminal for a task that has no pane", () => {
		const t = show(failed({ pane: undefined }));
		expect(button(t.querySelector(".outcome"), "Open terminal")).toBeUndefined();
	});

	test("cancelled stays neutral: a quiet line, no error bubble, no failure card", () => {
		const t = show(failed({ state: "cancelled", error: undefined }));
		expect(t.querySelector(".bubble.error")).toBeNull();
		expect(t.querySelector(".outcome")).toBeNull();
		expect(t.querySelector(".task-note").textContent).toContain("Cancelled");
	});
});

describe("presence (AGUI F10)", () => {
	test("the crewmate's face stands at the start of its message group, not on every message, with the time", () => {
		const finished = {
			...asking(),
			ask: undefined,
			state: "done",
			result: "ok",
			steps: [],
			finished_at: T0 + 60_000,
		};
		let t = show(finished, { groupStart: true });
		expect(t.querySelector(".msg-in .avatar svg")).not.toBeNull();
		close();
		t = show(finished, { groupStart: false });
		expect(t.querySelector(".msg-in .avatar")).not.toBeNull();
		expect(t.querySelector(".msg-in .avatar svg")).toBeNull();
		const time = t.querySelector("time.msg-time");
		expect(time.textContent).toMatch(/\d{2}:\d{2}/);
		expect(time.getAttribute("datetime")).toBe(new Date(T0 + 60_000).toISOString());
	});
});

describe("older tasks read their run when they come into view (AGUI F8)", () => {
	test("not before they are seen, and once", () => {
		const watchers = [];
		const Original = globalThis.IntersectionObserver;
		globalThis.IntersectionObserver = class {
			constructor(cb) {
				this.cb = cb;
				watchers.push(this);
			}
			observe() {}
			disconnect() {}
		};
		const read = [];
		const ensure = crew.ensureRun;
		crew.ensureRun = (c, id) => read.push([c, id]);
		try {
			show({ ...asking(), state: "done", ask: undefined, result: "ok", steps: [] });
			expect(read).toEqual([]);
			watchers[0].cb([{ isIntersecting: false }]);
			expect(read).toEqual([]);
			watchers[0].cb([{ isIntersecting: true }]);
			expect(read).toEqual([["crewmate-fixture", "task-asking"]]);
		} finally {
			globalThis.IntersectionObserver = Original;
			crew.ensureRun = ensure;
		}
	});
});

describe("a person outside the crew (#1317)", () => {
	// The task as hostd's own serializer writes it for an end user (testdata/crew, written by hostd's tests). The server has
	// one person, so no chat is "shared": the owner still reads who is asking, and through which app.
	test("is named on a server with one person: Eduardo (via Koatla)", () => {
		const t = show(normalizeTask(fixture("crewmate_task_end_user.json")));
		expect(t.textContent).toContain("Eduardo (via Koatla)");
		expect(t.textContent).toContain("Line 3 is stopped, what do I do?");
	});

	// The app names its people; the name is the app's text, not the team's markup (security review of #1317).
	test("a name with markup is shown as the text it is, and brings no element with it", () => {
		const name = "<img src=x onerror=alert(1)><b>Eduardo</b>";
		const t = show(
			normalizeTask({
				...fixture("crewmate_task_end_user.json"),
				author: { kind: "end_user", id: "owner", name, via: "<i>Koatla</i>" },
			}),
		);
		expect(t.textContent).toContain(`${name} (via <i>Koatla</i>)`);
		expect(t.querySelector("img[src='x'], b, i")).toBeNull();
		expect(t.textContent).not.toContain("You");
	});

	test("a task a member wrote is still not named on a server with one person", () => {
		const t = show(
			normalizeTask({
				...fixture("crewmate_task_end_user.json"),
				author: { kind: "member", id: "owner", name: "Matheus" },
			}),
		);
		expect(t.textContent).not.toContain("Matheus");
	});
});
