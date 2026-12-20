// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// The task rows of the thread as a person uses them, against the real `TaskMessage`, `ChatState` and store: a held call
// answered from its card, replies that never navigate the app, the words a crewmate wrote before it was stopped, the
// queue's own buttons, one Copy and one Retry per task, and long messages folded by how tall they are.
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "../../../../../../testdata/crew", name), "utf8"));
const suspended = fixture("crew_approval_suspended_codex.json");
const chunks = fixture("crew_text_chunks.json");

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
const svelteTransition = await import("svelte/transition");
await mockModule("svelte/transition", () => ({ ...svelteTransition, fly: instant(svelteTransition.fly) }));

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: cmd === "host_call" || a?.cmd ? (a?.cmd ?? cmd) : cmd, args: a?.args ?? a });
		return a?.cmd === "crewmate_tasks" ? { tasks: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "CopyButton", "DropdownMenu/DropdownMenu", "DropdownMenu/DropdownMenuItem");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: TaskMessage } = await import("./TaskMessage.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { applyChunk, parseTextChunk } = await import("#lib/crew/streamText.ts");

const T0 = 1_700_000_000_000;
let done: (() => void) | undefined;
const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
const button = (t, text) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.replace(/\s+/g, " ").trim() === text);
const byLabel = (t, label) => t.querySelector(`button[aria-label='${label}']`);
const clicks = (calls_, cmd) => calls_.filter((c) => c.cmd === cmd);

let chat;
let crewmate;
let written: string[];
function show(task, extra = {}, cm = crewmate) {
	const target = document.createElement("div");
	target.className = "chat-col";
	document.body.append(target);
	const app = flushSync(() =>
		mount(TaskMessage, {
			target,
			props: { task, crewmate: cm, hostKey: "", chat, groupStart: true, now: T0 + 12_000, ...extra },
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}
const base = { id: "t1", ts: T0, source: "desktop", prompt: "pick a deploy target", steps: [] };

beforeEach(() => {
	calls.length = 0;
	written = [];
	Object.defineProperty(navigator, "clipboard", {
		configurable: true,
		value: { writeText: async (s) => void written.push(s) },
	});
	chat = new ChatState();
	crewmate = { id: "crewmate-working", name: "Pat", role: "r", agent: "claude", state: "idle", queued: 0 };
	crew.selected = { hostKey: "", crewmateId: "crewmate-working" };
	crew.runs = {};
	crew.texts = {};
});
afterEach(() => (done?.(), (done = undefined)));

describe("a held call is answered from the task it belongs to", () => {
	test("a suspended task (nothing runs) offers Allow and Deny on its card, bound to the call's hash", async () => {
		crewmate.pending_approval = suspended.pending;
		const t = show(suspended.task);
		await settle();
		expect(!!button(t, "Allow once")).toBe(true);
		button(t, "Allow once").click();
		await until(() => clicks(calls, "agent_approve").length === 1, "the answer reaching hostd");
		expect(clicks(calls, "agent_approve")[0].args).toMatchObject({
			pane: suspended.pending.pane_key,
			req: suspended.pending.req,
			allow: true,
		});
	});

	test("with two tasks running, the prompt is under the task the call belongs to, not the oldest", async () => {
		crewmate.running_task = { id: "first" };
		crewmate.state = "working";
		crewmate.pending_approval = {
			...suspended.pending,
			suspended: false,
			pane_key: "crew:crewmate-working:second",
		};
		const first = show({ ...base, id: "first", state: "running", started_at: T0 });
		await settle();
		expect(!!button(first, "Allow once")).toBe(false);
		done();
		const second = show({ ...base, id: "second", state: "running", started_at: T0 });
		await settle();
		expect(!!button(second, "Allow once")).toBe(true);
	});
});

describe("what a crewmate writes is shown as untrusted text", () => {
	const reply = [
		"Opened [the PR](https://github.com/o/r/pull/1) and [bad](javascript:alert(1)).",
		"",
		'<img src="x" onerror="alert(1)"> <div style="position:fixed;inset:0">cover</div>',
		"",
		"```sh",
		"echo hi",
		"```",
	].join("\n");
	const doneTask = () => ({ ...base, state: "done", result: reply, finished_at: T0 + 1000 });

	test("raw HTML is text, a javascript link is inert, an http link stays", async () => {
		const t = show(doneTask());
		await settle();
		const md = t.querySelector(".md-result");
		expect(md.querySelector("img, div[style]")).toBeNull();
		expect(md.textContent).toContain('<div style="position:fixed;inset:0">');
		expect(md.querySelector("a[href^='javascript']")).toBeNull();
		expect(md.querySelector("a").getAttribute("href")).toBe("https://github.com/o/r/pull/1");
	});

	test("a click on a link opens the browser and never navigates the app", async () => {
		const t = show(doneTask());
		await settle();
		const ev = new MouseEvent("click", { bubbles: true, cancelable: true });
		t.querySelector(".md-result a").dispatchEvent(ev);
		expect(ev.defaultPrevented).toBe(true);
		await until(() => calls.some((c) => c.cmd === "open_url"), "the browser being asked to open it");
		expect(calls.find((c) => c.cmd === "open_url").args).toEqual({ url: "https://github.com/o/r/pull/1" });
	});

	test("every code block has a Copy that puts its code on the clipboard", async () => {
		const t = show(doneTask());
		await settle();
		const copy = t.querySelector("pre.code button");
		expect(copy).not.toBeNull();
		expect(copy.getAttribute("aria-label")).toBe("Copy code");
		copy.click();
		await until(() => written.length === 1, "the code being copied");
		expect(written[0]).toBe("echo hi");
	});
});

describe("what the crewmate said before it stopped", () => {
	const heard = chunks.reduce((s, c) => applyChunk(s, parseTextChunk(c)).state, undefined);
	for (const state of ["cancelled", "failed"]) {
		test(`a ${state} task keeps its last message, muted, under the outcome`, async () => {
			crew.texts = { t1: heard };
			const t = show({ ...base, state, error: state === "failed" ? "engine exited with 1" : undefined });
			await settle();
			const last = t.querySelector(".partial");
			expect(last).not.toBeNull();
			expect(last.textContent).toContain("Looking at the failing tests");
		});
	}

	test("a task that said nothing shows no partial message", async () => {
		const t = show({ ...base, state: "cancelled" });
		await settle();
		expect(t.querySelector(".partial")).toBeNull();
	});
});

describe("a queued task is managed where it stands", () => {
	const queued = { ...base, state: "queued" };

	test("× removes it from the queue and says so", async () => {
		const t = show(queued);
		byLabel(t, "Remove from queue").click();
		await until(() => clicks(calls, "crewmate_cancel").length === 1, "the cancel reaching hostd");
		expect(clicks(calls, "crewmate_cancel")[0].args).toMatchObject({ id: "crewmate-working", task: "t1" });
	});

	test("Edit takes it out of the queue and puts the request back in the box, in that order", async () => {
		const order = [];
		chat.editTask = async (x) => void order.push(`edit:${x.id}`);
		const t = show(queued);
		button(t, "Edit").click();
		await until(() => order.length === 1, "the request going back to the box");
		expect(clicks(calls, "crewmate_cancel")).toHaveLength(1);
		expect(order).toEqual(["edit:t1"]);
	});

	test("a task that is not queued has neither", async () => {
		const t = show({ ...base, state: "done", result: "ok" });
		expect(byLabel(t, "Remove from queue")).toBeNull();
	});
});

describe("one Copy and one Retry per task, and no silent re-run", () => {
	const finished = { ...base, state: "done", result: "short summary", reply_full: "the whole long reply" };

	test("a finished task has no Retry; its one Copy copies the whole reply, not the summary", async () => {
		const t = show(finished);
		await settle();
		expect(!!button(t, "Retry")).toBe(false);
		const copies = [...t.querySelectorAll("button")].filter((b) => /copy/i.test(b.textContent + b.ariaLabel));
		expect(copies).toHaveLength(1);
		copies[0].click();
		await until(() => written.length === 1, "the reply being copied");
		expect(written[0]).toBe("the whole long reply");
	});

	for (const state of ["failed", "cancelled"]) {
		test(`a ${state} task has Retry and Edit request, once each`, async () => {
			const edited = [];
			const retried = [];
			chat.editTask = async (x) => void edited.push(x.prompt);
			chat.retryTask = async (x) => void retried.push(x.prompt);
			const t = show({ ...base, state, error: "engine exited with 1" });
			await settle();
			expect([...t.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Retry")).toHaveLength(
				1,
			);
			button(t, "Retry").click();
			button(t, "Edit request").click();
			await settle();
			expect(retried).toEqual(["pick a deploy target"]);
			expect(edited).toEqual(["pick a deploy target"]);
		});
	}

	// Seen on a real crew server: a crewmate left with a folder outside its own directory failed every task with the
	// helper's "spawn failed: cwd outside the crewmate directory", and Retry only failed again. The ending says what is
	// wrong in words, and the one way out (another project) is the button.
	test("a task refused for a folder outside the crewmate says why and opens the project, never a Retry", async () => {
		const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
		const opened = [];
		const real = crewNav.openProfile;
		crewNav.openProfile = (...a) => void opened.push(a);
		try {
			const t = show({
				...base,
				state: "failed",
				error: "/srv/work/shop is a folder outside the crewmate's own directory: …",
				error_code: "crew.project.folder_outside",
			});
			await settle();
			expect(t.textContent).toContain("works in a folder it cannot reach");
			expect(t.textContent).not.toContain("outside the crewmate's own directory: …");
			expect(button(t, "Retry")).toBeFalsy();
			button(t, "Change project").click();
			expect(opened).toEqual([["", crewmate.id, "project"]]);
		} finally {
			crewNav.openProfile = real;
		}
	});

	test("Edit and resend in the menu puts any sent request back in the box, keeping what is typed", async () => {
		const edited = [];
		chat.editTask = async (x) => void edited.push(x.id);
		const t = show(finished);
		t.querySelector("button[aria-label='Task actions']").click();
		await settle();
		const item = [...document.querySelectorAll("[role=menuitem]")].find((e) =>
			e.textContent.includes("Edit and resend"),
		);
		expect(!!item).toBe(true);
		item.click();
		await settle();
		expect(edited).toEqual(["t1"]);
		expect(
			[...document.querySelectorAll("[role=menuitem]")].some((e) => e.textContent.trim() === "Retry"),
		).toBe(false);
	});
});

describe("vocabulary and money", () => {
	test("where a task came from is a phrase of the app, not the enum", async () => {
		const t = show({ ...base, source: "trigger", state: "queued" });
		expect(t.querySelector(".msg-out").textContent).toContain("Automation");
		expect(t.querySelector(".msg-out").textContent).not.toContain("trigger");
	});

	test("the cost is money in the app's locale: two decimals, more only when it is cents of a cent", async () => {
		const t = show({ ...base, state: "done", result: "ok", usage: { cost_usd: 1.5 } });
		await settle();
		expect(t.querySelector(".outcome .facts").textContent).toContain("$1.50");
		done();
		const small = show({ ...base, state: "done", result: "ok", usage: { cost_usd: 0.0123 } });
		await settle();
		expect(small.querySelector(".outcome .facts").textContent).toContain("$0.0123");
	});
});

describe("long messages fold by how tall they are", () => {
	let original;
	beforeEach(() => {
		original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollHeight");
		// happy-dom has no layout: a box is tall when it holds a lot of text.
		Object.defineProperty(HTMLElement.prototype, "scrollHeight", {
			configurable: true,
			get() {
				return this.textContent.length > 300 ? 1200 : 20;
			},
		});
	});
	afterEach(() => {
		if (original) Object.defineProperty(HTMLElement.prototype, "scrollHeight", original);
		else delete HTMLElement.prototype.scrollHeight;
	});

	test("a long pasted prompt folds behind Show more, and Show less folds it again", async () => {
		const t = show({ ...base, state: "queued", prompt: "word ".repeat(200) });
		await settle();
		expect(!!button(t, "Show more")).toBe(true);
		button(t, "Show more").click();
		await settle();
		expect(!!button(t, "Show less")).toBe(true);
		button(t, "Show less").click();
		await settle();
		expect(!!button(t, "Show more")).toBe(true);
	});

	test("a long reply folds whether or not it is split into messages", async () => {
		const sections = Array.from({ length: 6 }, (_, i) => `## Part ${i}\n\n${"text ".repeat(40)}`).join(
			"\n\n",
		);
		const t = show({ ...base, state: "done", result: sections });
		await settle();
		expect(!!button(t, "Show more")).toBe(true);
	});

	test("a short message has no fold", async () => {
		const t = show({ ...base, state: "done", result: "ok" });
		await settle();
		expect(!!button(t, "Show more")).toBe(false);
	});
});
