// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";

// Budgets that stop work (#692), against the real components. The payloads are what the Rust serializers wrote
// (`task_actions.json` from `TaskAction`, `crewmate_budget.json` from a real hostd's `crewmate_list` and a stopped task:
// crates/atlas-host/src/crew/tests/budget.rs); only the Tauri boundary is stubbed, and it records what the app sends.
const fixtures = join(import.meta.dir, "../../../../../testdata/crew");
const actions = JSON.parse(readFileSync(join(fixtures, "task_actions.json"), "utf8"));
const wire = JSON.parse(readFileSync(join(fixtures, "crewmate_budget.json"), "utf8"));
const agents = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../crates/atlas-core/data/agents.json"), "utf8"),
);
const card = actions.find((a) => a.kind === "budget");

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: TaskActionCard } = await import("./chat/TaskActionCard.svelte");
const { default: BudgetRows } = await import("./settings/BudgetRows.svelte");
const { ChatState } = await import("./chat/chat.svelte.ts");
const { normalizeTask } = await import("./wire.ts");
const { taskError, usdEngineLabels, usdEnginesText, budgetTitle } = await import("./budget.ts");

// Every render of a test is cleaned up after it, not only the last one: a test that renders twice left the first card
// (a role=alert) in the page for the tests of other files.
const cleanups: (() => void)[] = [];
beforeEach(() => {
	calls.length = 0;
});
afterEach(() => {
	for (const c of cleanups.splice(0)) c();
});

const settle = async () => {
	for (let i = 0; i < 10; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

function render(component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	cleanups.push(() => (unmount(app), target.remove()));
	return target;
}

const button = (t: Element, text: string) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.trim().includes(text));

describe("the budget card", () => {
	const props = () => ({
		action: card,
		taskId: "t1",
		crewmateId: "c1",
		crewmateName: "Ana",
		hostKey: "",
		chat: new ChatState(),
	});

	test("says which limit is used up and how much, in the numbers' own unit", async () => {
		const target = render(TaskActionCard, props());
		await settle();
		expect(target.textContent).toContain("Ana used its tokens for today");
		expect(target.textContent).toContain("2,150,000 of 2,000,000 tokens today");
		const usd = render(TaskActionCard, {
			...props(),
			action: { ...card, limit: "usd_per_day", used: 5.4, max: 5 },
		});
		await settle();
		expect(usd.textContent).toContain("$5.40 of $5.00 today");
		expect(budgetTitle("tasks_per_day", "Ana")).toBe("Ana started all the tasks it may start today");
	});

	test("Raise for today and Stop answer with the words hostd takes", async () => {
		const target = render(TaskActionCard, props());
		await settle();
		button(target, "Raise for today").click();
		await settle();
		button(target, "Stop task").click();
		await settle();
		const answers = calls.filter((c) => c.cmd === "crewmate_action_answer");
		expect(answers.map((c) => c.args.value)).toEqual(["raise", "stop"]);
		expect(answers[0].args).toMatchObject({ id: "c1", task: "t1" });
	});
});

describe("the wire", () => {
	test("the budget card is a card this build knows, not an update to install", () => {
		const t = normalizeTask({
			id: "t",
			ts: 1,
			source: "test",
			prompt: "",
			state: "waiting_action",
			action: card,
		});
		expect(t.action.kind).toBe("budget");
	});
});

describe("what a task ended with", () => {
	test("a task the owner stopped says so in the app's language, whatever English hostd wrote", () => {
		const t = { ...wire.stopped_task, error: "Interrompida no cartão de orçamento." };
		expect(taskError(t)).toBe("Stopped from its budget card.");
	});

	test("a task stopped at its wall time names the limit it ran under", () => {
		const t = { error: "x", error_code: "crew.budget.wall_time", run: { budget: { wall_minutes: 1 } } };
		expect(taskError(t)).toBe("Stopped: this task ran for its limit of 1 minute.");
		expect(taskError({ ...t, run: { budget: { wall_minutes: 60 } } })).toContain("60 minutes");
		// Without the limit on the record the sentence hostd wrote is what there is.
		expect(taskError({ ...t, run: undefined })).toBe("x");
	});

	test("any other error is hostd's text", () => {
		expect(taskError({ error: "agent exited (code 1)" })).toBe("agent exited (code 1)");
	});
});

describe("which engines report a cost", () => {
	test("the list is the registry's reports_usd, not a list typed in the app", () => {
		const fromFile = agents.filter((a) => a.reports_usd).map((a) => a.label);
		expect(usdEngineLabels()).toEqual(fromFile);
		expect(fromFile.length).toBeGreaterThan(0);
		expect(fromFile.length).toBeLessThan(agents.length);
		for (const label of fromFile) expect(usdEnginesText()).toContain(label);
	});
});

describe("the budget rows of a crewmate", () => {
	const crewmate = { id: "c1", name: "Ana", ...wire.crewmate };

	test("show what is used of each limit, and raise for today only while a limit is used up", async () => {
		const target = render(BudgetRows, { crewmate });
		await settle();
		expect(target.textContent).toContain("Tasks started: 1 of 1");
		expect(target.textContent).toContain("Tokens: 0 of 2,000,000");
		expect(target.textContent).toContain("Cost: $0.00 of $5.00");
		expect(target.textContent).toContain("Up to 60 minutes per task");
		expect(target.textContent).toContain("A daily limit is used up");
		// The sentence about cost names the engines the registry says report one.
		expect(target.textContent).toContain(agents.find((a) => a.reports_usd).label);

		button(target, "Raise for today").click();
		await settle();
		const sent = calls.filter((c) => c.cmd === "crewmate_budget_raise");
		expect(sent).toHaveLength(1);
		expect(sent[0].args).toMatchObject({ id: "c1" });
		expect(typeof sent[0].args.command_id).toBe("string");
	});

	test("a crewmate under its limits has no raise button; one with no budget shows nothing", async () => {
		const under = { ...crewmate, budget: { ...crewmate.budget, over: [] }, over_budget: undefined };
		const target = render(BudgetRows, { crewmate: under });
		await settle();
		expect(button(target, "Raise for today")).toBeUndefined();
		const none = render(BudgetRows, { crewmate: { id: "c2", name: "Bo" } });
		await settle();
		expect(none.textContent.trim()).toBe("");
	});

	test("a dollar limit on a crewmate that records no cost says it never stops it", async () => {
		const target = render(BudgetRows, {
			crewmate: { ...crewmate, budget: { ...crewmate.budget, usd_reported: false } },
		});
		await settle();
		expect(target.textContent).toContain("records no cost");
	});
});
