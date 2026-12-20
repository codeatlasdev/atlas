// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// What a running task says it is doing: only from what hostd really reported (run events), never an indefinite spinner.
// Starting the engine before anything is heard, the tool it runs, thinking between calls, and the engine's silence with
// Stop and the terminal beside it. The real `TaskMessage` and run state; only the Tauri boundary is scripted.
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

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a?.cmd, args: a?.args });
		return a?.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount } = await import("svelte");
const { default: TaskMessage } = await import("./TaskMessage.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { applyRun, parseRunLine } = await import("#lib/crew/runEvents.ts");

const NOW = 1_700_000_100_000;
const running = {
	id: "t-1",
	prompt: "fix it",
	state: "running",
	ts: NOW - 60_000,
	started_at: NOW - 60_000,
	pane: "crew:c1:t-1",
};
let seq = 0;
const feed = (events) => {
	let s = crew.runs["t-1"];
	for (const event of events)
		s = applyRun(
			s,
			parseRunLine({ crewmate_id: "c1", task_id: "t-1", seq: ++seq, ts: 1_700_000_040, event }),
		).state;
	crew.runs["t-1"] = s;
};

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	seq = 0;
	crew.selected = { hostKey: "", crewmateId: "c1" };
	crew.runs = {};
	crew.texts = {};
});
afterEach(() => {
	done?.();
	done = undefined;
	crew.runs = {};
});

function show(crewmate = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const mate = {
		id: "c1",
		name: "Juninho",
		role: "r",
		agent: "omp",
		state: "working",
		queued: 0,
		...crewmate,
	};
	const app = flushSync(() =>
		mount(TaskMessage, {
			target,
			props: {
				task: running,
				crewmate: mate,
				hostKey: "",
				chat: new ChatState(),
				groupStart: true,
				now: NOW,
				onterminal() {},
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	const button = (text) =>
		[...target.querySelectorAll(".working button")].find((b) => b.textContent.trim() === text);
	return {
		target,
		button,
		working: () => target.querySelector(".working")?.textContent.replace(/\s+/g, " ") ?? "",
	};
}

describe("the line of a running task", () => {
	test("before anything of the engine is heard it says it is starting, with the time it has been", () => {
		feed([{ type: "phase", phase: "running" }]);
		const { working } = show();
		expect(working()).toContain("Starting omp");
		expect(working()).toContain("1m");
	});

	test("with a tool running it says what the tool is, and between calls it says it is thinking", () => {
		feed([
			{ type: "phase", phase: "running" },
			{ type: "tool_started", call_id: "a", tool: "Read", summary: "src/app.ts" },
		]);
		const first = show();
		expect(first.working()).toContain("Reading app.ts");
		close();
		feed([
			{ type: "tool_ended", call_id: "a", tool: "Read", ok: true, duration_ms: 40, summary: "src/app.ts" },
		]);
		expect(show().working()).toContain("Thinking");
	});

	test("the engine's silence is said in minutes, with Stop beside it; Stop asks hostd to cancel the task", async () => {
		feed([
			{ type: "phase", phase: "running" },
			{ type: "stalled", secs: 130 },
		]);
		const { working, button } = show({ engine: { kind: "omp" } });
		// Told 130 s of silence 60 s before NOW: it has lasted 190 s by now.
		expect(working()).toContain("No answer from omp for 3 min");
		// A headless engine has no terminal to open.
		expect(button("Open terminal")).toBeUndefined();
		button("Stop").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await until(() => calls.some((c) => c.cmd === "crewmate_cancel"), "the cancel reaching hostd");
		expect(calls.find((c) => c.cmd === "crewmate_cancel").args).toMatchObject({ task: "t-1" });
	});

	test("a terminal-backed task offers its terminal too", () => {
		feed([
			{ type: "phase", phase: "running" },
			{ type: "stalled", secs: 130 },
		]);
		const { button } = show();
		expect(button("Open terminal")).toBeTruthy();
		expect(button("Stop")).toBeTruthy();
	});

	test("the next thing the engine does takes the silence away; a long tool is not a silent engine", () => {
		feed([
			{ type: "phase", phase: "running" },
			{ type: "stalled", secs: 130 },
		]);
		feed([{ type: "tool_started", call_id: "b", tool: "Bash", summary: "cargo test -p atlas-host" }]);
		const { working, button } = show();
		expect(working()).toContain("Running the tests");
		expect(working()).not.toContain("No answer");
		expect(button("Stop")).toBeUndefined();
	});
});

function close() {
	done?.();
	done = undefined;
}
