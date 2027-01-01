// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// Incident: the chat header's Terminal button switched the app into the IDE and opened the crewmate's task terminal as a
// tab of whatever local project was open, among its file tree and atlas.yaml errors. Now the terminal opens in the
// crewmate's own view; the IDE workspace (project, tabs, mode) is never touched, and Back returns to the chat. Real view,
// stores and header; the Tauri boundary is scripted and the two terminal widgets (xterm.js, the native view) are stand-ins
// that name the pty they were given.
let ptys: unknown[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a?: { cmd?: string }) => {
		if (cmd === "workspace_load") return { doc: null, recovered: null };
		if (cmd === "host_pty_list") return ptys;
		return a?.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuSub",
	"DropdownMenu/DropdownMenuSubTrigger",
	"DropdownMenu/DropdownMenuRadioGroup",
	"DropdownMenu/DropdownMenuRadioItem",
	"ContextMenu",
	"Button",
);
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});

const { default: NamedStub } = await import("../../../../test/NamedStub.svelte");
const stub = (anchor, props) => NamedStub(anchor, { name: `terminal:${props.pty}` });
// The theme store is Vite-only (`import.meta.glob`): stubbed so the real terminal modules can be read for the restore below.
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
// The real components come back when this file ends (mockModule's default): later files of the same process (the terminal's
// own tests) must get the real Terminal, not this stub.
await mockModule(resolve(import.meta.dir, "../../components/Terminal.svelte"), () => ({ default: stub }));
await mockModule(resolve(import.meta.dir, "../../components/GpuTerminal.svelte"), () => ({ default: stub }));

const { flushSync, mount, unmount } = await import("svelte");
const { default: CrewmateView } = await import("../../../routes/(app)/CrewmateView.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { taskTerminal } = await import("./taskTerminal.svelte.ts");

const running = { id: "t1", pane: "crew:c1:t1" };
const mate = (extra = {}) => ({
	id: "c1",
	name: "Ada",
	role: "reviewer",
	agent: "omp",
	approval: "ask",
	state: "working",
	queued: 0,
	running_task: running,
	...extra,
});
const task = {
	id: "t1",
	ts: 1_700_000_000_000,
	source: "desktop",
	prompt: "tidy the deploy scripts",
	state: "running",
	pane: "crew:c1:t1",
};
const pty = (extra = {}) => ({
	pty: "p9",
	cwd: "/w",
	argv: ["claude"],
	scope: { pane_key: "crew:c1:t1" },
	title: "",
	created_at: 1,
	exited: null,
	pid: 3,
	host: "ssh:crew@box",
	...extra,
});

let done: (() => void) | undefined;
beforeEach(() => {
	crew.servers = [{ key: "ssh:crew@box", name: "Box", ok: true, crewmates: [mate()], paused: false }];
	crew.selected = { hostKey: "ssh:crew@box", crewmateId: "c1", hostName: "Box" };
	crew.tasks = [task];
	crew.tasksLoading = false;
	// An IDE project of the person's, open and in front of nothing: the Crew workspace is up.
	ws.doc.worktrees = [{ id: "w1", repoId: "w1", path: "/tmp/w", name: "w", isMain: true }];
	ws.doc.tabs = [];
	ws.doc.groups = [];
	ws.doc.layouts = {};
	ws.doc.selected = "w1";
	ws.view = "crew";
	taskTerminal.open = null;
	ptys = [pty()];
});
afterEach(() => {
	done?.();
	done = undefined;
});

function open() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(CrewmateView, { target }));
	done = () => (unmount(app), target.remove());
	return target;
}
const button = (target: Element, text: string) =>
	[...target.querySelectorAll("button")].find(
		(b) => (b.textContent.trim() || b.getAttribute("aria-label")) === text,
	) as HTMLButtonElement;

describe("the Terminal button of a crewmate's chat", () => {
	test("shows the task's terminal in the crewmate's view, named, and leaves the IDE workspace untouched; Back returns to the chat", async () => {
		const target = open();
		await until(() => button(target, "Terminal"), "the Terminal button");
		button(target, "Terminal").click();
		await until(() => target.querySelector("[data-testid=crew-task-terminal]"), "the terminal view");

		const view = target.querySelector("[data-testid=crew-task-terminal]");
		expect(view.getAttribute("data-pty")).toBe("p9");
		expect(view.textContent).toContain("Ada's terminal");
		expect(view.textContent).toContain("tidy the deploy scripts");
		expect(view.textContent).toContain("on Box");
		expect(view.querySelector("[data-stub=terminal\\:p9]")).not.toBeNull();
		// The chat gave way to it; the header (and the way out) stays.
		expect(target.querySelector("textarea")).toBeNull();
		// The IDE workspace never moved: same mode, same project, no tab.
		expect(ws.view).toBe("crew");
		expect(ws.doc.selected).toBe("w1");
		expect(ws.doc.tabs).toEqual([]);

		button(target, "Back to chat").click();
		await until(() => target.querySelector("textarea"), "the chat again");
		expect(target.querySelector("[data-testid=crew-task-terminal]")).toBeNull();
	});

	test("says the task ended on top of its last output when the pty already exited", async () => {
		ptys = [pty({ exited: { code: 0 } })];
		taskTerminal.open = { hostKey: "ssh:crew@box", crewmateId: "c1", taskId: "t1", pty: ptys[0] };
		const target = open();
		await until(() => target.querySelector("[data-testid=crew-task-terminal]"), "the terminal view");
		expect(target.textContent).toContain("The task ended");
	});

	test("says it too when the crewmate stops running the task while its terminal is open", async () => {
		const target = open();
		await until(() => button(target, "Terminal"), "the Terminal button");
		button(target, "Terminal").click();
		await until(() => target.querySelector("[data-testid=crew-task-terminal]"), "the terminal view");
		expect(target.textContent).not.toContain("The task ended");
		crew.servers = [{ ...crew.servers[0], crewmates: [mate({ running_task: undefined, state: "idle" })] }];
		await until(() => target.textContent.includes("The task ended"), "the ended notice");
	});

	test("another crewmate's chat does not inherit the open terminal", async () => {
		taskTerminal.open = { hostKey: "ssh:crew@box", crewmateId: "c2", pty: pty() };
		const target = open();
		await until(() => target.querySelector("textarea"), "the chat");
		expect(target.querySelector("[data-testid=crew-task-terminal]")).toBeNull();
		await until(() => taskTerminal.open === null, "the stale terminal dropped");
	});

	test("a running task that has no terminal yet gets a disabled button that says why, and a headless engine none", async () => {
		crew.servers = [{ ...crew.servers[0], crewmates: [mate({ running_task: { id: "t1" } })] }];
		const target = open();
		await until(() => button(target, "Terminal"), "the Terminal button");
		const b = button(target, "Terminal");
		expect(b.disabled).toBe(true);
		expect(b.title).toBe("The terminal is not up yet: it opens as soon as the task starts.");
		b.click();
		expect(taskTerminal.open).toBeNull();
	});

	test("a headless engine's chat has no Terminal button", async () => {
		crew.servers = [{ ...crew.servers[0], crewmates: [mate({ engine: { kind: "claude" } })] }];
		const target = open();
		await until(() => target.querySelector(".head-btn.danger"), "the header");
		expect(button(target, "Terminal")).toBeUndefined();
	});

	test("a task whose terminal is gone opens nothing and the chat stays", async () => {
		ptys = [];
		const target = open();
		await until(() => button(target, "Terminal"), "the Terminal button");
		button(target, "Terminal").click();
		await new Promise((r) => setTimeout(r, 30));
		expect(target.querySelector("[data-testid=crew-task-terminal]")).toBeNull();
		expect(target.querySelector("textarea")).not.toBeNull();
		expect(ws.doc.tabs).toEqual([]);
	});
});
