// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// The run events, the working strip and the attention list as a person sees them, against the real components, the
// real `crew` store and the real hostd payloads (testdata/crew, written by hostd's own tests): a headless
// claude task and a terminal task both show tool rows with their status; an attention entry clears when answered.
// Only the Tauri boundary is stubbed: `host_call` answers from the fixtures and records every command.
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../../testdata/crew", name), "utf8"));
const headless = fixture("crew_run_headless.json");
const terminal = fixture("crew_run_terminal.json");
const mixed = fixture("crew_attention_mixed.json");

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let attentionReply: unknown = mixed;
let attentionFails = false;
let sinceEvents: unknown[] = [];
let caps = ["crew", "crew_run_events"];
const listeners: Record<string, (e: { payload: unknown }) => void> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		if (cmd === "crew_servers_list") return [];
		if (cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		switch (a.cmd) {
			case "crewmate_list":
				return { crewmates: [working()], paused: false };
			case "info":
				return { caps };
			case "crew_attention":
				if (attentionFails) throw new Error("hostd: boom");
				return attentionReply;
			case "crew_run_since":
				return { events: sinceEvents, last_seq: 0, more: false, truncated: false };
			case "crewmate_tasks":
				return { tasks: [] };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, cb: (e: { payload: unknown }) => void) => {
		listeners[name] = cb;
		return () => {};
	},
}));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ToolRows } = await import("./ToolRows.svelte");
const { default: WorkingStrip } = await import("./WorkingStrip.svelte");
const { default: AttentionView } = await import("./AttentionView.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");
const { applyRun, parseRunLine, toolRows } = await import("#lib/crew/runEvents.ts");
const { fmtDuration } = await import("./runView.ts");

function working() {
	return {
		id: "crewmate-1",
		name: "Pat",
		role: "r",
		agent: "claude",
		approval: "ask",
		state: "working",
		queued: 0,
		running_task: { id: "task-1", pane: "crew:crewmate-1:task-1" },
	};
}

const settle = async () => {
	for (let i = 0; i < 30; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
let done: (() => void) | undefined;
function show(component, props = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	done = () => (unmount(app), target.remove());
	return target;
}
const rowsOf = (lines) => {
	let state;
	for (const raw of lines) state = applyRun(state, parseRunLine(raw)).state;
	return toolRows(state);
};

beforeEach(async () => {
	calls.length = 0;
	attentionReply = mixed;
	attentionFails = false;
	sinceEvents = [];
	caps = ["crew", "crew_run_events"];
	crew.runs = {};
	crew.attention = {};
	crew.servers = [{ key: "", name: "This computer", crewmates: [working()], ok: true, runCap: true }];
	crewView.value = "chat";
});
afterEach(() => {
	done?.();
	done = undefined;
	// Opening an attention entry focuses its task in the shared store; left set, it stops every later chat test's
	// thread from following the bottom (chatThread.test.ts in the reversed one-process run).
	crew.focusTask = null;
});

describe("tool rows", () => {
	test("a headless claude task shows a row per call in plain words, with its status and duration; the raw tool and command are one click away", () => {
		const t = show(ToolRows, { rows: rowsOf(headless) });
		const items = [...t.querySelectorAll("li")];
		expect(items.map((li) => li.dataset.status)).toEqual(["failed", "ok"]);
		expect(items[0].textContent).toContain("Running ls");
		expect(items[0].textContent).not.toContain("missing-dir");
		expect(items[0].textContent).toContain("Failed");
		expect(items[1].textContent).toContain("Done");
		expect(items[0].textContent).toContain(fmtDuration(1250));
		expect(t.querySelector("section").getAttribute("aria-label")).toBe("Tool calls");
		const head = items[0].querySelector("button.head");
		expect(head.getAttribute("aria-expanded")).toBe("false");
		head.click();
		flushSync();
		expect(head.getAttribute("aria-expanded")).toBe("true");
		expect(items[0].querySelector(".raw code.tool").textContent).toBe("Bash");
		expect(items[0].querySelector(".raw .summary").textContent).toBe("ls missing-dir");
		head.click();
		flushSync();
		expect(items[0].querySelector(".raw")).toBeNull();
	});

	test("a terminal task shows the same rows: a call the hook did not report a result for is done, not failed", () => {
		const t = show(ToolRows, { rows: rowsOf(terminal) });
		const items = [...t.querySelectorAll("li")];
		expect(items.map((li) => [li.dataset.status, li.textContent.includes("lib.rs")])).toEqual([
			["ok", false],
			["failed", true],
		]);
		expect(items[0].textContent).toContain("Running the tests");
	});

	test("a call that has not ended says it is running, and its time ticks with the clock", () => {
		const rows = rowsOf(headless.slice(0, 2));
		const t = show(ToolRows, { rows, now: rows[0].startedAt + 7000 });
		const li = t.querySelector("li");
		expect(li.dataset.status).toBe("running");
		expect(li.textContent).toContain("Running");
		expect(li.querySelector(".time").textContent).toBe(fmtDuration(7000));
	});

	test("consecutive reads are one row with a count, and open to every file", () => {
		const read = (i) => ({
			seq: i,
			callId: `r${i}`,
			tool: "Read",
			summary: `src/f${i}.ts`,
			status: "ok",
			startedAt: i,
		});
		const t = show(ToolRows, {
			rows: [read(1), read(2), read(3), { ...read(4), tool: "Edit", summary: "src/a.ts" }],
		});
		const items = [...t.querySelectorAll("li")];
		expect(items).toHaveLength(2);
		expect(items[0].querySelector(".what").textContent).toBe("Read 3 files");
		items[0].querySelector("button.head").click();
		flushSync();
		expect([...items[0].querySelectorAll(".raw .summary")].map((e) => e.textContent)).toEqual([
			"src/f1.ts",
			"src/f2.ts",
			"src/f3.ts",
		]);
	});

	test("a long list folds the finished calls but never a failed one, and unfolds on click", () => {
		const row = (i, status) => ({ callId: `c${i}`, tool: "Bash", summary: `cmd ${i}`, status, startedAt: i });
		const rows = Array.from({ length: 20 }, (_, i) => row(i, i === 1 ? "failed" : "ok"));
		const t = show(ToolRows, { rows });
		const items = [...t.querySelectorAll("li")];
		expect(items).toHaveLength(9);
		expect(items.some((li) => li.dataset.status === "failed")).toBe(true);
		const fold = t.querySelector("button.fold");
		expect(fold.textContent).toContain("11 earlier calls");
		fold.click();
		flushSync();
		expect(t.querySelectorAll("li")).toHaveLength(20);
		expect(t.querySelector("button.fold").textContent).toContain("Show fewer");
	});

	test("no rows, nothing", () => {
		expect(show(ToolRows, { rows: [] }).querySelector("section")).toBeNull();
	});
});

describe("the store folds the pushes of a task", () => {
	test("the real pushes of a terminal task become rows; a skipped number reads the rest back", async () => {
		await crew.init();
		calls.length = 0;
		const push = listeners["host://event"];
		// Opened mid-run: the first push seen is the fourth, and hostd has stored it by the time it is read back.
		sinceEvents = terminal.slice(0, 4);
		push({ payload: terminal[3] });
		await settle();
		const since = calls.find((c) => c.cmd === "crew_run_since");
		expect(since.args).toMatchObject({ id: "crewmate-1", task: "task-1", seq: 0 });
		expect(toolRows(crew.runs["task-1"]).map((r) => r.callId)).toEqual(["toolu_t1", "toolu_t2"]);
		// The rest arrive as pushes and are not a gap.
		calls.length = 0;
		for (const raw of terminal.slice(4)) push({ payload: raw });
		await settle();
		expect(calls.filter((c) => c.cmd === "crew_run_since")).toEqual([]);
		expect(crew.runs["task-1"].phase).toBe("done");
		expect(toolRows(crew.runs["task-1"]).map((r) => r.status)).toEqual(["ok", "failed"]);
	});

	test("a server without the capability is never asked for the events it does not have", async () => {
		caps = ["crew"];
		await crew.init();
		calls.length = 0;
		listeners["host://event"]({ payload: terminal[3] });
		await settle();
		expect(calls.filter((c) => c.cmd === "crew_run_since")).toEqual([]);
	});
});

describe("the working strip", () => {
	test("says how many crewmates work and, opened, which call each is in the middle of", async () => {
		crew.runs = { "task-1": rowsOfState(headless.slice(0, 2)) };
		const t = show(WorkingStrip);
		expect(t.textContent).toContain("Working · 1");
		t.querySelector("button.head").click();
		await settle();
		const row = t.querySelector("button.row");
		expect(row.textContent).toContain("Pat");
		expect(row.textContent).toContain("ls missing-dir");
		expect(row.getAttribute("aria-label")).toBe("Open Pat");
	});

	test("shows nothing while nobody works and nothing waits", () => {
		crew.servers[0].crewmates = [{ ...working(), state: "idle", running_task: undefined }];
		expect(show(WorkingStrip).querySelector(".strip")).toBeNull();
	});

	test("the chip counts what waits and opens the attention view", async () => {
		await crew.loadAttention();
		const t = show(WorkingStrip);
		const chip = t.querySelector("button.needs");
		expect(chip.textContent).toContain("Needs you · 2");
		chip.click();
		expect(crewView.value).toBe("attention");
	});

	// #1236: pull requests that are all blocked stay listed, with nothing to press.
	test("a repository with only blocked pull requests is not counted as waiting", async () => {
		await crew.loadAttention();
		crew.attention[""].entries.push({
			id: "merge_ready:o/r",
			kind: "merge_ready",
			crewmateId: "crewmate-1",
			ready: 0,
			since: 1,
		});
		expect(show(WorkingStrip).querySelector("button.needs").textContent).toContain("Needs you · 2");
	});
});

function rowsOfState(lines) {
	let state;
	for (const raw of lines) state = applyRun(state, parseRunLine(raw)).state;
	return state;
}

describe("the attention view", () => {
	test("lists what waits oldest first, each with what it is and what answering means", async () => {
		const t = show(AttentionView);
		await settle();
		const items = [...t.querySelectorAll("li")];
		expect(items).toHaveLength(2);
		expect(items[0].textContent).toContain("Pat");
		expect(items[0].textContent).toContain("Wants to run Bash");
		expect(items[0].textContent).toContain("Allow or deny");
		expect(items[1].textContent).toContain("Gerente");
		expect(items[1].textContent).toContain("Needs a choice");
		expect(items[1].textContent).toContain("Pick one option");
		expect(items[0].textContent).toContain("Waiting 42s");
	});

	test("opening an entry goes to its crewmate and its task", async () => {
		crew.servers[0].crewmates = [{ ...working(), id: "crewmate-2", name: "Gerente" }, working()];
		const t = show(AttentionView);
		await settle();
		t.querySelectorAll("button.entry")[1].click();
		await settle();
		expect(crewView.value).toBe("chat");
		expect(crew.focusTask).toBe("task-2");
		expect(crew.selected.crewmateId).toBe("crewmate-2");
	});

	test("each row is a focusable button with a chevron, and Enter or a click opens its crewmate at the task", async () => {
		crew.servers[0].crewmates = [{ ...working(), id: "crewmate-2", name: "Gerente" }, working()];
		const t = show(AttentionView);
		await settle();
		const buttons = [...t.querySelectorAll("li button.entry")];
		expect(buttons).toHaveLength(2);
		for (const b of buttons) {
			expect(b.tagName).toBe("BUTTON");
			expect(b.tabIndex).toBeGreaterThanOrEqual(0);
			expect(b.querySelector("svg.go")).not.toBeNull();
		}
		// Enter on a button is a click (the browser's own rule): the handler is the one under test.
		buttons[0].focus();
		expect(document.activeElement).toBe(buttons[0]);
		buttons[0].click();
		await settle();
		expect(crew.selected.crewmateId).toBe("crewmate-1");
		expect(crew.focusTask).toBe("task-1");
		buttons[1].click();
		await settle();
		expect(crew.selected.crewmateId).toBe("crewmate-2");
		expect(crew.focusTask).toBe("task-2");
	});

	const btn = (root, label) =>
		[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === label);

	test("a held call is denied from its row, without opening the chat", async () => {
		const t = show(AttentionView);
		await settle();
		const row = t.querySelector('li[data-kind="approval"]');
		btn(row, "Deny").click();
		await settle();
		const sent = calls.find((c) => c.cmd === "agent_approve");
		expect(sent.args).toMatchObject({ pane: "crew:crewmate-1:task-1", allow: false, scope: "once" });
		expect(sent.args.req).toBe(mixed.entries[0].answer.req);
		expect(crewView.value).toBe("chat");
		expect(crew.focusTask).toBeNull();
	});

	test("a card whose answers are the agent's own options is reviewed in the chat, not answered blindly", async () => {
		const t = show(AttentionView);
		await settle();
		const row = t.querySelector('li[data-kind="card"]');
		expect(btn(row, "Review")).toBeDefined();
		expect(btn(row, "staging")).toBeUndefined();
	});

	test("a failed task is dismissed from its row with crew_attention_dismiss", async () => {
		attentionReply = fixture("crew_attention_failed.json");
		const t = show(AttentionView);
		await settle();
		btn(t.querySelector('li[data-kind="failed"]'), "Dismiss").click();
		await settle();
		expect(calls.find((c) => c.cmd === "crew_attention_dismiss").args).toMatchObject({
			id: "crewmate-1",
			task: "task-1",
		});
	});

	test("an entry that was answered is gone when hostd pushes the change", async () => {
		await crew.init();
		const t = show(AttentionView);
		await settle();
		expect(t.querySelectorAll("li")).toHaveLength(2);
		attentionReply = { entries: [mixed.entries[1]] };
		listeners["host://event"]({ payload: fixture("crew_attention_event.json") });
		await settle();
		const items = [...t.querySelectorAll("li")];
		expect(items).toHaveLength(1);
		expect(items[0].textContent).toContain("Gerente");
		attentionReply = { entries: [] };
		listeners["host://event"]({ payload: { ev: "crew_attention", count: 0 } });
		await settle();
		expect(t.querySelectorAll("li")).toHaveLength(0);
		expect(t.textContent).toContain("Nothing is waiting for you.");
	});

	test("says so when a crew server cannot list them, and when reading fails (with a Retry that reads again)", async () => {
		crew.servers[0].runCap = false;
		let t = show(AttentionView);
		await settle();
		expect(t.textContent).toContain("older and does not list");
		done();
		crew.servers[0].runCap = true;
		attentionFails = true;
		t = show(AttentionView);
		await settle();
		expect(t.querySelector("[role=alert]").textContent).toContain("Could not read what needs you");
		attentionFails = false;
		calls.length = 0;
		[...t.querySelectorAll("button")].find((b) => b.textContent.includes("Retry")).click();
		await settle();
		expect(calls.filter((c) => c.cmd === "crew_attention")).toHaveLength(1);
		expect(t.querySelectorAll("li")).toHaveLength(2);
	});
});
