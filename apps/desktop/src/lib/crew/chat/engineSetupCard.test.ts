// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// A task hostd ended with `crew.engine.needs_signin` / `crew.engine.not_installed` (crew/engine_login.rs): the thread says
// so in the crewmate's voice and the button does the one thing that fixes it. The real `TaskMessage`, `ChatState`, the
// real workspace store and the real Button; only the Tauri boundary is scripted, and it records every host call.
const motion = await import("#lib/crew/motion.ts");
const instant = (transition) => (node, params) => ({
	...transition(node, params),
	delay: 0,
	duration: 0,
});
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
let engineState = "needs_signin";
let blocked: string | null = null;
let events: ((e: { payload: unknown }) => void)[] = [];
const loginPty = {
	pty: "login-1",
	cwd: "/",
	argv: ["omp", "login"],
	scope: {},
	title: "",
	created_at: 1,
	exited: null,
	pid: 9,
	host: "ssh:crew@box",
};
let frames: ((b: ArrayBuffer) => void) | undefined;
tauriMock("@tauri-apps/api/core", () => ({
	Channel: class {
		constructor(cb: (b: ArrayBuffer) => void) {
			frames = cb;
		}
	},
	invoke: async (
		cmd: string,
		a: { cmd: string; args: Record<string, unknown> },
	) => {
		if (cmd === "workspace_load") return { doc: null, recovered: null };
		if (cmd === "host_pty_list") return [loginPty];
		if (cmd === "crew_agent_install") {
			calls.push({ cmd, args: a });
			return null;
		}
		if (cmd === "pty_stream") {
			calls.push({ cmd, args: a });
			return 1;
		}
		calls.push({ cmd: a?.cmd ?? cmd, args: a?.args ?? {} });
		if (a?.cmd === "crew_engine_login")
			return { engine: "omp", pty: "login-1" };
		if (a?.cmd === "pty_attach") return {};
		if (a?.cmd === "crew_engine_status" && a.args.ready_for)
			return { engines: [], blocked };
		if (a?.cmd === "crew_engine_status")
			return { engines: [{ engine: "omp", state: engineState }] };
		return a?.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (_name: string, cb) => {
		events.push(cb);
		return () => {};
	},
}));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount } = await import("svelte");
const { default: CrewChatView } =
	await import("../../../../test/CrewChatHarness.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const task = (code, extra = {}) => ({
	id: "t-1",
	prompt: "fix the footer",
	state: "failed",
	ts: 1_700_000_000_000,
	started_at: 1_700_000_000_000,
	finished_at: 1_700_000_000_500,
	error: "omp is not signed in on this server",
	error_code: code,
	...extra,
});

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	events = [];
	engineState = "needs_signin";
	blocked = null;
	frames = undefined;
	crew.tasks = [];
	crew.selected = { hostKey: "ssh:crew@box", crewmateId: "c1" };
	crew.servers = [
		{
			key: "ssh:crew@box",
			name: "Crew box",
			crewmates: [],
			ok: true,
			conn: "ok",
		},
	];
	ws.doc.worktrees = [
		{ id: "w1", repoId: "w1", path: "/tmp/w", name: "w", isMain: true },
	];
	ws.doc.tabs = [];
	ws.doc.groups = [];
	ws.doc.layouts = {};
	ws.doc.selected = "w1";
});
afterEach(() => {
	done?.();
	done = undefined;
});

function show(t, crewmate = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const chat = new ChatState();
	const mate = {
		id: "c1",
		name: "Juninho",
		role: "r",
		agent: "omp",
		state: "idle",
		queued: 0,
		...crewmate,
	};
	const app = flushSync(() =>
		mount(CrewChatView, {
			target,
			props: {
				task: t,
				crewmate: mate,
				hostKey: "ssh:crew@box",
				chat,
				groupStart: true,
				now: 0,
				onterminal() {},
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	const button = (text) =>
		[...target.querySelectorAll("button")].find(
			(b) => b.textContent.trim() === text,
		);
	const click = (text) => {
		const b = button(text);
		if (!b) throw new Error(`no "${text}" button in: ${target.textContent}`);
		b.dispatchEvent(new MouseEvent("click", { bubbles: true }));
	};
	return { target, chat, button, click };
}

const sent = () => calls.filter((c) => c.cmd === "crewmate_task");

describe("a task whose engine is not signed in", () => {
	test("says it in the crewmate's voice, names the server, and offers the sign-in instead of Retry", () => {
		const { target, button } = show(task("crew.engine.needs_signin"));
		expect(target.textContent).toContain(
			"omp is not connected on Crew box. Connect it and I can start.",
		);
		expect(button("Connect omp")).toBeTruthy();
		expect(button("Retry")).toBeUndefined();
		// Not the raw engine error, and not the "nothing finished" facts of an ordinary failure.
		expect(target.textContent).not.toContain("is not signed in on this server");
	});

	test("Connect starts the engine's own sign-in as that crewmate and shows its terminal in the card, with no project open", async () => {
		const { click, target } = show(task("crew.engine.needs_signin"));
		click("Connect omp");
		await until(
			() => target.querySelector(".term input"),
			"the sign-in terminal in the card",
		);
		expect(calls.find((c) => c.cmd === "crew_engine_login").args).toMatchObject(
			{
				engine: "omp",
				crewmate: "c1",
				host: "ssh:crew@box",
			},
		);
		expect(calls.find((c) => c.cmd === "pty_attach").args).toMatchObject({
			pty: "login-1",
			output: false,
		});
		// No tab: a crew-only person has no worktree to hold one.
		expect(ws.doc.tabs).toEqual([]);
	});

	test("the sign-in's output appears in the card, streamed by the pty's id alone (the desktop routes it to the server that made it)", async () => {
		const { click, target } = show(task("crew.engine.needs_signin"));
		click("Connect omp");
		await until(() => frames, "the output stream");
		const stream = calls.find((c) => c.cmd === "pty_stream");
		expect(stream.args.pty).toBe("login-1");
		expect(stream.args.host).toBeUndefined();
		const text = new TextEncoder().encode("Paste code here > ");
		const frame = new Uint8Array([0, ...text]);
		frames(frame.buffer);
		await until(
			() =>
				target
					.querySelector(".term pre")
					?.textContent.includes("Paste code here"),
			"the output",
		);
	});

	test("what is typed in the card goes to the sign-in terminal as a line", async () => {
		const { click, target } = show(task("crew.engine.needs_signin"));
		click("Connect omp");
		await until(
			() => target.querySelector(".term input"),
			"the terminal input",
		);
		const input = target.querySelector(".term input");
		input.value = "sk-123";
		input.dispatchEvent(new Event("input", { bubbles: true }));
		input.dispatchEvent(
			new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
		);
		await until(
			() => calls.some((c) => c.cmd === "pty_write"),
			"the line reaching the terminal",
		);
		const w = calls.find((c) => c.cmd === "pty_write").args;
		expect(w.pty).toBe("login-1");
		expect(atob(w.data)).toBe("sk-123\r");
	});

	test("a server where crewmates share the crew user's sign-in is asked for that one, never a crewmate's", async () => {
		const { click } = show(task("crew.engine.needs_signin"), {
			hook_task_unbound: true,
		});
		click("Connect omp");
		await until(
			() => calls.some((c) => c.cmd === "crew_engine_login"),
			"the login request",
		);
		expect(
			calls.find((c) => c.cmd === "crew_engine_login").args.crewmate,
		).toBeUndefined();
	});

	test("when the terminal ends signed in, the card says so and Retry sends the same task again", async () => {
		const { target, click, button } = show(task("crew.engine.needs_signin"));
		click("Connect omp");
		await until(() => events.length > 0, "the exit listener");
		await until(
			() => target.textContent.includes("Waiting for the sign-in"),
			"the card saying it waits",
		);
		engineState = "signed_in";
		for (const cb of events)
			cb({ payload: { ev: "pty_exit", pty: "login-1" } });
		await until(() => button("Retry"), "Retry after the sign-in");
		expect(
			calls.find((c) => c.cmd === "crew_engine_status").args,
		).toMatchObject({
			refresh: true,
			crewmate: "c1",
		});
		expect(target.textContent).toContain("omp is connected");
		click("Retry");
		await until(() => sent().length === 1, "the task sent again");
		expect(sent()[0].args.prompt).toBe("fix the footer");
	});

	test("another terminal's exit is not this sign-in, and a sign-in that did not take says so with no Retry", async () => {
		const { target, click, button } = show(task("crew.engine.needs_signin"));
		click("Connect omp");
		await until(() => events.length > 0, "the exit listener");
		for (const cb of events)
			cb({ payload: { ev: "pty_exit", pty: "some-other" } });
		await new Promise((r) => setTimeout(r, 20));
		expect(calls.some((c) => c.cmd === "crew_engine_status")).toBe(false);
		for (const cb of events)
			cb({ payload: { ev: "pty_exit", pty: "login-1" } });
		await until(
			() => target.textContent.includes("still not connected"),
			"the still-signed-out line",
		);
		expect(button("Retry")).toBeUndefined();
		expect(button("Connect omp")).toBeTruthy();
	});
});

describe("an engine that is not connected, before anything is sent", () => {
	const fine = (extra = {}) =>
		task(undefined, {
			state: "done",
			error: undefined,
			result: "ok",
			...extra,
		});

	test("the chat says so above the box at once and connects it there, with nothing to retry", async () => {
		blocked = "needs_signin";
		const { target, click, button } = show(fine());
		await until(() => button("Connect omp"), "the card above the box");
		expect(target.textContent).toContain("omp is not connected on Crew box.");
		click("Connect omp");
		await until(() => events.length > 0, "the exit listener");
		await until(
			() => target.textContent.includes("Waiting for the sign-in"),
			"the card saying it waits",
		);
		engineState = "signed_in";
		blocked = null;
		for (const cb of events)
			cb({ payload: { ev: "pty_exit", pty: "login-1" } });
		await until(
			() => !target.textContent.includes("omp is not connected"),
			"the card gone",
		);
		expect(button("Retry")).toBeUndefined();
		expect(sent()).toEqual([]);
	});

	test("nothing is said when the next task would start, nor by a server that does not know the question", async () => {
		for (const answer of [null, undefined]) {
			blocked = answer;
			const { target } = show(fine());
			await until(
				() => calls.some((c) => c.args.ready_for === "c1"),
				"the question",
			);
			await new Promise((r) => setTimeout(r, 20));
			expect(target.textContent).not.toContain("is not connected");
			done();
			done = undefined;
			calls.length = 0;
		}
	});

	test("a task that failed for it keeps the one card: it is not said twice", async () => {
		blocked = "needs_signin";
		const { target } = show(task("crew.engine.needs_signin"));
		await new Promise((r) => setTimeout(r, 20));
		expect(
			target.textContent.split("omp is not connected on Crew box").length,
		).toBe(2);
		expect(calls.some((c) => c.args.ready_for)).toBe(false);
	});
});

describe("several tasks failed for the same engine", () => {
	test("only the newest carries the Connect card; the older ones are a plain failed line", () => {
		const older = task("crew.engine.needs_signin", {
			id: "t-1",
			ts: 1_700_000_000_000,
		});
		const newer = task("crew.engine.needs_signin", {
			id: "t-2",
			ts: 1_700_000_100_000,
		});
		crew.tasks = [newer, older];
		const first = show(older);
		expect(first.button("Connect omp")).toBeUndefined();
		expect(first.target.textContent).toContain(
			"omp is not signed in on this server",
		);
		expect(first.target.textContent).not.toContain(
			"Connect it and I can start",
		);
		done();
		const second = show(newer);
		expect(second.button("Connect omp")).toBeTruthy();
	});

	test("a failure for another reason in between does not take the card from the newest engine failure", () => {
		const engine = task("crew.engine.needs_signin", {
			id: "t-1",
			ts: 1_700_000_000_000,
		});
		const other = task(undefined, {
			id: "t-2",
			ts: 1_700_000_100_000,
			error: "agent exited (code 1)",
		});
		crew.tasks = [other, engine];
		expect(show(engine).button("Connect omp")).toBeTruthy();
	});
});

describe("a task whose engine is not installed", () => {
	test("on a crew server the card installs it, then asks the engine again", async () => {
		engineState = "needs_signin";
		const { target, click, button } = show(
			task("crew.engine.not_installed", { error: "omp is not installed" }),
		);
		expect(target.textContent).toContain("omp is not installed on Crew box.");
		click("Install omp");
		await until(
			() => calls.some((c) => c.cmd === "crew_agent_install"),
			"the install",
		);
		expect(calls.find((c) => c.cmd === "crew_agent_install").args).toEqual({
			hostKey: "ssh:crew@box",
			agentId: "omp",
		});
		// Installed but not signed in: the card turns into the sign-in one.
		await until(
			() => button("Connect omp"),
			"the sign-in button after the install",
		);
	});
});

describe("any other failure", () => {
	test("keeps the plain sentence and Retry: the card is only for the engine codes", () => {
		const { target, button } = show(
			task(undefined, { error: "agent exited (code 1)" }),
		);
		expect(target.textContent).toContain("agent exited (code 1)");
		expect(button("Retry")).toBeTruthy();
		expect(button("Connect omp")).toBeUndefined();
	});
});
