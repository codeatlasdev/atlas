// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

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
const { default: AttentionView } = await import("./AttentionView.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");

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
beforeEach(async () => {
	calls.length = 0;
	attentionReply = mixed;
	attentionFails = false;
	sinceEvents = [];
	caps = ["crew", "crew_run_events"];
	crew.runs.clear();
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

const calls_ = (id) => crew.runs.get(id)?.items.filter((i) => i.kind === "tool") ?? [];

describe("the store folds the pushes of a task", () => {
	test("the real pushes of a terminal task become rows; a skipped number reads the rest back", async () => {
		await crew.init();
		calls.length = 0;
		const push = listeners["host://event"];
		// Opened mid-run: the first push seen is the fourth, and hostd has stored it by the time it is read back.
		sinceEvents = terminal.slice(0, 4);
		push({ payload: terminal[3] });
		// The fold loads with the first event.
		await until(() => calls.some((c) => c.cmd === "crew_run_since"), "the missed events asked for");
		await settle();
		const since = calls.find((c) => c.cmd === "crew_run_since");
		expect(since.args).toMatchObject({ id: "crewmate-1", task: "task-1", seq: 0 });
		expect(calls_("task-1").map((r) => r.callId)).toEqual(["toolu_t1", "toolu_t2"]);
		// The rest arrive as pushes and are not a gap.
		calls.length = 0;
		for (const raw of terminal.slice(4)) push({ payload: raw });
		await settle();
		expect(calls.filter((c) => c.cmd === "crew_run_since")).toEqual([]);
		expect(crew.runs.get("task-1").phase).toBe("done");
		expect(calls_("task-1").map((r) => r.status)).toEqual(["unknown", "failed"]);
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
