// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** A crewmate's held calls and questions are the shared chat's docked cards: what is shown, pressed and sent to hostd. */
import "../../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, describe, expect, setSystemTime, test } from "bun:test";
import { readFileSync } from "node:fs";
import { tauriMock } from "../../../../test/tauri.ts";

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let refuse: string | undefined;
let whole: unknown;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd?: string; args?: Record<string, unknown> }) => {
		if (_cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		if (refuse === a.cmd) throw new Error("server says no");
		if (a.cmd === "agent_approval_input") return { tool_input: whole };
		return { tasks: [] };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});

const { flushSync, mount, unmount } = await import("svelte");
const { default: CrewChatView } = await import("../../../../test/CrewChatHarness.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { answeredByOther } = await import("./answeredBy.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// The read the store schedules after an answer is not this file's subject.
const scheduleRefresh = crew.scheduleRefresh;
crew.scheduleRefresh = () => {};
afterAll(() => (crew.scheduleRefresh = scheduleRefresh));

let now = 1_700_000_100_000;
let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	refuse = undefined;
	crew.tasks = [];
	crew.focusTask = null;
	crew.tasksError = "";
	crew.settledBy = {};
	localStorage.clear();
	crew.runs.clear();
	setSystemTime(new Date((now += 10_000)));
});
afterEach(() => {
	done?.();
	done = undefined;
	setSystemTime();
	crew.dispose();
});

const settle = async () => {
	for (let i = 0; i < 5; i++) {
		await new Promise((r) => setTimeout(r, 0));
		flushSync();
	}
};
const later = () => setSystemTime(new Date((now += 400)));

const push = (req: string, task = "t1", branch = "feat/coupon") => ({
	req,
	tool_name: "Bash",
	tool_input: { command: `git push origin ${branch}` },
	pane_key: `crew:c1:${task}`,
	action_hash: `hash-${req}`,
});
const task = (id: string, extra = {}) => ({
	id,
	ts: 1_700_000_000_000,
	source: "desktop",
	prompt: `ask ${id}`,
	state: "running",
	...extra,
});
const ask = (extra = {}) => ({
	id: "a1",
	question: "Which database?",
	options: [
		{ key: "A", title: "Postgres" },
		{ key: "B", title: "MariaDB" },
	],
	...extra,
});

function show({ held = [], tasks = [task("t1")], device, approvalRecords }: any = {}) {
	const mate = {
		id: "c1",
		name: "Ada",
		role: "Review",
		agent: "omp",
		approval: "ask",
		state: held.length ? "needs_you" : "working",
		queued: 0,
		running_task: { id: "t1" },
		...(held.length ? { pending_approval: held[0] } : {}),
		...(held.length > 1 ? { pending_approvals: held } : {}),
	};
	crew.servers = [
		{
			key: "",
			name: "Here",
			ok: true,
			crewmates: [mate],
			paused: false,
			...(device ? { device } : {}),
			...(approvalRecords ? { approvalRecordsCap: true } : {}),
		},
	];
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "Here" };
	crew.tasks = tasks;
	const chat = new ChatState();
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewChatView, { target, props: { tasks, crewmate: mate, hostKey: "", chat } }),
	);
	done = () => (unmount(app), target.remove());
	return { target, chat };
}

const dock = (t: Element) => t.querySelector(".dock-card");
const heading = (t: Element) => dock(t)?.querySelector("[data-card] h3")?.textContent.trim();
const box = (t: Element) => t.querySelector("textarea");
const press = (on: Element, key: string) => {
	on.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
	flushSync();
};
const type = (t: Element, text: string) => {
	box(t).value = text;
	box(t).dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};
const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd).map((c) => c.args);

describe("a crewmate's held push", () => {
	test("is docked above the box, naming the act with the command in sight, and said once", async () => {
		const { target } = show({ held: [push("r1")] });
		await settle();
		expect(heading(target)).toBe("Push feat/coupon to origin?");
		expect(dock(target).querySelector("pre").textContent).toBe("git push origin feat/coupon");
		expect(target.querySelectorAll("[data-card]")).toHaveLength(1);
		expect(target.textContent).not.toContain("Needs your approval");
		expect(box(target).placeholder).toBe("Or write your answer");
	});

	test("words typed after the card, then Enter, deny it with those words as the reason", async () => {
		const { target } = show({ held: [push("r1")] });
		await settle();
		later();
		type(target, "push to a new branch");
		press(box(target), "Enter");
		await settle();
		expect(sent("agent_approve")).toEqual([
			expect.objectContaining({
				pane: "crew:c1:t1",
				req: "r1",
				allow: false,
				comment: "push to a new branch",
			}),
		]);
		expect(sent("crewmate_task")).toEqual([]);
		expect(dock(target)).toBeNull();
		expect(target.textContent).toContain("push to a new branch");
	});

	test("1 allows it once, 2 for the task", async () => {
		for (const [key, scope] of [
			["1", "once"],
			["2", "task"],
		]) {
			calls.length = 0;
			const { target } = show({ held: [push(`r-${key}`)] });
			await settle();
			later();
			press(box(target), key);
			await settle();
			expect(sent("agent_approve")).toEqual([expect.objectContaining({ allow: true, scope })]);
			done();
			done = undefined;
		}
	});

	test("keys and buttons answer nothing for a device without the right, and the card says why", async () => {
		const { target } = show({ held: [push("r1")], device: { scopes: ["read", "act"] } });
		await settle();
		later();
		press(box(target), "1");
		press(box(target), "3");
		await settle();
		expect(sent("agent_approve")).toEqual([]);
		expect(dock(target).querySelector("[data-card] [role=note]").textContent).toContain("approv");
		expect([...dock(target).querySelectorAll("button")].map((b) => b.textContent.trim())).toEqual([]);
	});

	test("an answer that does not arrive keeps the card and says why", async () => {
		refuse = "agent_approve";
		const { target } = show({ held: [push("r1")] });
		await settle();
		later();
		press(box(target), "1");
		await settle();
		expect(dock(target).querySelector("[role=alert]").textContent).toContain("server says no");
	});

	test("two held calls come one at a time, in the order of their tasks", async () => {
		const { target } = show({
			held: [push("r2", "t2", "two"), push("r1", "t1", "one")],
			tasks: [task("t1"), task("t2")],
		});
		await settle();
		expect(dock(target).textContent).toContain("1 of 2");
		expect(heading(target)).toBe("Push one to origin?");
		later();
		press(box(target), "1");
		await settle();
		expect(heading(target)).toBe("Push two to origin?");
		later();
		press(box(target), "3");
		await settle();
		expect(sent("agent_approve").map((a) => [a.req, a.allow])).toEqual([
			["r1", true],
			["r2", false],
		]);
	});

	test("answered by another person, the card leaves and the thread says who", async () => {
		// hostd's own event (testdata/crew, written by its test).
		const event = JSON.parse(
			readFileSync(
				new URL("../../../../../../testdata/crew/approval_done_answered_by.json", import.meta.url),
				"utf8",
			),
		);
		const other = answeredByOther(event)!;
		const { target } = show({ held: [push(other.req)] });
		await settle();
		crew.settledBy = { [other.req]: other.answer };
		await settle();
		expect(dock(target)).toBeNull();
		expect(target.textContent).toContain("Ana · Telegram");
	});
});

describe("a crewmate's question", () => {
	test("a refused answer keeps the card, the words and the reason why", async () => {
		refuse = "crewmate_answer";
		const { target } = show({ tasks: [task("t1", { ask: ask() })] });
		await settle();
		later();
		type(target, "SQLite");
		press(box(target), "Enter");
		await settle();
		expect(dock(target).querySelector("[role=alert]").textContent).toContain("server says no");
		expect(box(target).value).toBe("SQLite");
	});

	test("a /readonly message is a task of its own, not the answer", async () => {
		const { target } = show({ tasks: [task("t1", { ask: ask() })] });
		await settle();
		later();
		type(target, "/readonly check the logs");
		press(box(target), "Enter");
		await settle();
		expect(sent("crewmate_answer")).toEqual([]);
		expect(sent("crewmate_task")).toEqual([
			expect.objectContaining({ prompt: "check the logs", read_only: true }),
		]);
	});

	test("is docked once, and answered by its number", async () => {
		const { target } = show({ tasks: [task("t1", { ask: ask() })] });
		await settle();
		expect(heading(target)).toBe("Which database?");
		expect(target.querySelectorAll("[data-card]")).toHaveLength(1);
		expect(target.textContent).not.toContain("Needs your answer");
		expect(target.textContent).not.toContain("Write the number");
		later();
		press(box(target), "2");
		await settle();
		expect(sent("crewmate_answer")).toEqual([expect.objectContaining({ ask_id: "a1", key: "B" })]);
		expect(dock(target)).toBeNull();
	});

	test("is answered by words written in the box", async () => {
		const { target } = show({ tasks: [task("t1", { ask: ask() })] });
		await settle();
		later();
		type(target, "SQLite for now");
		press(box(target), "Enter");
		await settle();
		expect(sent("crewmate_answer")).toEqual([
			expect.objectContaining({ ask_id: "a1", text: "SQLite for now" }),
		]);
	});

	test("that takes no free text is not answered by words", async () => {
		const { target } = show({ tasks: [task("t1", { ask: ask({ allow_text: false }) })] });
		await settle();
		later();
		type(target, "SQLite");
		press(box(target), "Enter");
		await settle();
		expect(sent("crewmate_answer")).toEqual([]);
		expect(sent("crewmate_task")).toEqual([expect.objectContaining({ prompt: "SQLite" })]);
	});
});

describe("what only the crew knows of a held call", () => {
	test("a rule of the policy is named by its label with its reason, and a protected path says why, each once", async () => {
		const { target } = show({
			held: [
				{
					...push("r1"),
					rule: {
						id: "org.no-push",
						label: "Asks before pushing to main",
						reason: "Releases stay with people",
					},
					reasked_after_restart: true,
				},
			],
		});
		await settle();
		const said = dock(target).textContent;
		expect(said.split("Held by policy rule: Asks before pushing to main.")).toHaveLength(2);
		expect(said).toContain("Releases stay with people");
		expect(said).not.toContain("org.no-push");
		expect(said).toContain("again");
	});

	test("a rail offers no grant for the task", async () => {
		const { target } = show({ held: [{ ...push("r1"), rail: "destructive" }] });
		await settle();
		later();
		press(box(target), "2");
		await settle();
		expect(sent("agent_approve")).toEqual([]);
		expect(dock(target).textContent).not.toContain("Allow for this task");
	});

	// The 3 days of a suspended call, hostd's own payload (crew_approval_suspended_codex.json).
	test("a suspended call says nothing runs, once, and its task keeps only the way out", async () => {
		const fx = JSON.parse(
			readFileSync(
				new URL("../../../../../../testdata/crew/crew_approval_suspended_codex.json", import.meta.url),
				"utf8",
			),
		);
		const pending = { ...fx.pending, pane_key: "crew:c1:t1" };
		const { target } = show({
			approvalRecords: true,
			held: [pending],
			tasks: [task("t1", { state: "waiting_action", action: fx.task.action })],
		});
		await settle();
		expect(target.textContent.split("Nothing is running")).toHaveLength(1);
		expect(target.textContent.split("The agent is not running")).toHaveLength(2);
		const buttons = [...target.querySelectorAll("button")].map((b) => b.textContent.trim());
		expect(buttons).toContain("Cancel task");
		later();
		press(box(target), "1");
		await settle();
		expect(sent("agent_approve")).toEqual([
			expect.objectContaining({ req: pending.req, allow: true, action_hash: pending.action_hash }),
		]);
	});
});

// #1153: an input too large for the event is read whole before anything may allow it.
describe("a held call whose input was left out of the event", () => {
	const omitted = () => ({
		...push("r1"),
		tool_input: null,
		tool_input_omitted: { bytes: 1234567, sha256: "ab".repeat(32) },
	});

	test("cannot be allowed until the whole input is read and shown, and denying never waits", async () => {
		refuse = "agent_approval_input";
		const { target } = show({ held: [omitted()] });
		await settle();
		later();
		press(box(target), "1");
		await settle();
		expect(sent("agent_approve")).toEqual([]);
		const button = (text) =>
			[...dock(target).querySelectorAll("button")].find((b) => b.textContent.trim().startsWith(text));
		expect(button("Allow").disabled).toBe(true);
		refuse = undefined;
		button("Load it again").click();
		await settle();
		expect(sent("agent_approval_input")).toHaveLength(2);
		press(box(target), "3");
		await settle();
		expect(sent("agent_approve")).toEqual([expect.objectContaining({ allow: false })]);
	});
});

describe("a large input that was read whole", () => {
	test("is shown, and allowing it names its digest", async () => {
		const sha = "ab".repeat(32);
		whole = { command: "cargo test --all" };
		const { target } = show({
			held: [{ ...push("r9"), tool_input: null, tool_input_omitted: { bytes: 1234567, sha256: sha } }],
		});
		await settle();
		expect(dock(target).querySelector("pre").textContent).toBe("cargo test --all");
		later();
		press(box(target), "1");
		await settle();
		expect(sent("agent_approve")).toEqual([expect.objectContaining({ allow: true, input_sha256: sha })]);
	});
});

// Before the held call reaches this desktop, a suspended call's task says it waits and offers the way out.
describe("a suspended task whose call has not arrived", () => {
	test("names the call, says nothing runs, and offers the cancel", async () => {
		const fx = JSON.parse(
			readFileSync(
				new URL("../../../../../../testdata/crew/crew_approval_suspended_codex.json", import.meta.url),
				"utf8",
			),
		);
		const { target } = show({ tasks: [task("t1", { state: "waiting_action", action: fx.task.action })] });
		await settle();
		expect(target.textContent).toContain("Waiting for your approval to run Bash");
		expect(target.textContent).toContain("Nothing is running");
		expect(dock(target)).toBeNull();
		expect([...target.querySelectorAll("button")].some((b) => b.textContent.trim() === "Cancel task")).toBe(
			true,
		);
	});
});

// Nobody allows what they have not been shown: the card's one command is not the whole call.
describe("the arguments a held call has besides what the card shows", () => {
	const held = (tool_name: string, tool_input: unknown) => ({ ...push("r1"), tool_name, tool_input });

	test.each([
		["Bash", { command: "ls", dangerouslyDisableSandbox: true }, "dangerouslyDisableSandbox: true"],
		["mcp__db__run", { query: "select 1", target: "prod\u202E" }, "target: prod\\u202e"],
	])("%s: every other argument is in sight, unseen characters written out", async (tool, input, line) => {
		const { target } = show({ held: [held(tool, input)] });
		await settle();
		expect(dock(target).textContent).toContain(line);
	});
});
