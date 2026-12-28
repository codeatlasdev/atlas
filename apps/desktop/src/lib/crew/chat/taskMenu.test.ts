// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// AGUI F10 / AuditChat M1: a task has an overflow menu (the kit's DropdownMenu) with Copy task id, Retry, Open in terminal
// and Stop, each only where it applies.
// Transitions run to their end at once, so unmounting a test never aborts one mid-way.
const instant = (transition) => (node, params) => ({ ...transition(node, params), delay: 0, duration: 0 });
const motion = await import("#lib/crew/motion.ts");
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
const svelteTransition = await import("svelte/transition");
await mockModule("svelte/transition", () => ({ ...svelteTransition, fly: instant(svelteTransition.fly) }));

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a?.cmd, args: a?.args });
		return a?.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "DropdownMenu/DropdownMenu", "DropdownMenu/DropdownMenuItem");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewChatView } = await import("../../../../test/CrewChatHarness.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());

let done: (() => void) | undefined;
afterEach(() => (done?.(), (done = undefined)));
const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

function show(task, extra = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const crewmate = { id: "c1", name: "Pat", role: "r", agent: "claude", state: "idle", queued: 0 };
	const app = flushSync(() =>
		mount(CrewChatView, {
			target,
			props: {
				task,
				crewmate,
				hostKey: "",
				chat: new ChatState(),
				groupStart: true,
				now: 1,
				onterminal() {},
				...extra,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}
const base = { id: "t1", ts: 1, source: "desktop", prompt: "go", steps: [] };
const items = (t) => [...document.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());

async function openMenu(t) {
	const trigger = t.querySelector("button[aria-label='Task actions']");
	expect(trigger).not.toBeNull();
	trigger.click();
	await settle();
}

describe("a task's menu", () => {
	test("a running task with a pane can be copied, opened in the terminal and stopped; not retried", async () => {
		crew.selected = { hostKey: "", crewmateId: "c1" };
		const t = show({ ...base, state: "running", pane: "crew:c1:t1" });
		await openMenu(t);
		expect(items(t)).toEqual(["Copy task id", "Open terminal", "Stop"]);
		[...document.querySelectorAll("[role=menuitem]")].find((e) => e.textContent.includes("Stop")).click();
		await until(() => calls.some((c) => c.cmd === "crewmate_cancel"), "the task is stopped");
		expect(calls.find((c) => c.cmd === "crewmate_cancel").args).toMatchObject({ id: "c1", task: "t1" });
	});

	test("a finished task without a pane can be copied and edited and resent; there is nothing to stop or re-run", async () => {
		const t = show({ ...base, state: "done", result: "ok" });
		await openMenu(t);
		expect(items(t)).toEqual(["Copy task id", "Edit and resend"]);
	});
});
