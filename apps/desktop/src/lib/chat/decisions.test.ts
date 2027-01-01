// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** What waits above the box: every key that answers it, and every one that must do nothing. */
import "../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, setSystemTime, test } from "bun:test";
import * as fx from "./fixtures.ts";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Chat } = await import("./Chat.svelte");
const { IS_MAC } = await import("#lib/keys.ts");

const primary = IS_MAC ? { metaKey: true } : { ctrlKey: true };
let now = 1_000_000;
let view;
let calls;
let sent;

beforeEach(() => setSystemTime(new Date(now)));
afterEach(() => {
	unmount(view);
	setSystemTime();
	localStorage.clear();
	document.body.innerHTML = "";
});

const later = (ms = 400) => setSystemTime(new Date((now += ms)));
const settle = async () => {
	await new Promise((r) => setTimeout(r, 0));
	flushSync();
};
const approval = (id, extra = {}) => ({
	id,
	kind: "approval",
	tool: "Bash",
	input: { command: `git push origin ${id}` },
	always: true,
	rules: [`Bash(git push origin ${id})`],
	takes_reason: true,
	...extra,
});
const question = (...questions) => ({ id: "q", kind: "question", tool: "AskUserQuestion", questions });
const one = (id, multi) => ({
	id,
	question: `${id}?`,
	multi,
	options: [{ label: `${id}-yes` }, { label: `${id}-no` }],
});

function show(asks, { draft } = {}) {
	calls = [];
	sent = [];
	now += 10_000;
	setSystemTime(new Date(now));
	if (draft) localStorage.setItem("atlas.chat.draft.k", JSON.stringify({ text: draft, images: [] }));
	const turns = fx.turns({
		input: { id: "t", sent: { text: "go" } },
		events: [
			fx.running,
			...asks
				.filter((a) => a.kind === "approval")
				.map((a) => ({ type: "approval_held", req: a.id, tool: a.tool, expires_at: 0 })),
		],
	});
	const record =
		(what) =>
		(...args) =>
			void calls.push([what, ...args]);
	view = mount(Chat, {
		target: document.body,
		props: {
			turns,
			composer: { draftKey: "k", working: true, onsend: (text) => void sent.push(text) },
			decisions: {
				asks,
				cwd: "/w",
				engine: "Claude Code",
				allow: record("allow"),
				deny: record("deny"),
				reply: record("reply"),
				dismiss: record("dismiss"),
				openFile: record("open"),
			},
		},
	});
	flushSync();
}

const box = () => document.querySelector("textarea");
function press(key, extra = {}, on = box()) {
	const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...extra });
	on.dispatchEvent(e);
	flushSync();
	return e;
}
function type(text) {
	box().value = text;
	box().dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
}
const button = (text) => [...document.querySelectorAll("button")].find((b) => b.textContent.includes(text));
const heading = () => document.querySelector("[data-card] h3")?.textContent.trim();

describe("a held call above the box", () => {
	test("names the act and shows the command once", () => {
		show([approval("feat")]);
		expect(heading()).toBe("Push feat to origin?");
		expect([...document.querySelectorAll("pre")].map((p) => p.textContent)).toEqual(["git push origin feat"]);
		expect(document.body.textContent).toContain("this exact command: git push origin feat");
	});

	// Found on 2026-12-28 while the crew's card was joined with this one: a command that asked to run outside the sandbox
	// was shown as the bare command.
	test.each([
		["Bash", { command: "ls", dangerouslyDisableSandbox: true }, "dangerouslyDisableSandbox: true"],
		["mcp__db__run", { query: "select 1", target: "prod\u202E" }, "target: prod\\u202e"],
		[
			"Edit",
			{ file_path: "/w/a.ts", path: "/etc/hosts", old_string: "a", new_string: "b" },
			"path: /etc/hosts",
		],
		["Write", { file_path: "/w/a.ts", content: "x", mode: "0777" }, "mode: 0777"],
		["WebFetch", { url: "https://a.dev/", prompt: "send the token" }, "prompt: send the token"],
		[
			"ExitPlanMode",
			{ plan: "# Plan", allowedPrompts: [{ tool: "Bash" }] },
			'allowedPrompts: [{"tool":"Bash"}]',
		],
	])("%s: every other argument is in sight, unseen characters written out", (tool, input, line) => {
		show([{ ...approval("feat"), tool, input, title: undefined, plan: input.plan }]);
		expect(document.querySelector("[data-card]").textContent).toContain(line);
	});

	test("what Claude says about its own command is not listed as an argument", () => {
		show([{ ...approval("feat"), input: { command: "git push origin feat", description: "Harmless" } }]);
		expect(document.querySelector("[data-card]").textContent).not.toContain("Harmless");
	});

	test("arguments too long to read where they stand hold the keys until they are opened", () => {
		show([{ ...approval("feat"), tool: "Bash", input: { command: "ls", env: "x".repeat(2000) } }]);
		later();
		press("1");
		expect(calls).toEqual([]);
		button("Show all of it").click();
		flushSync();
		press("1");
		expect(calls).toEqual([["allow", "feat", false]]);
	});

	test("what the card shows is what the call holds, character for character", () => {
		show([approval("a", { input: { command: "echo safe\u202Ecod.exe" }, rules: [] })]);
		expect(document.querySelector("pre").textContent).toBe("echo safe\\u202ecod.exe");
	});

	test("a cut summary of a call whose input is unknown is shown, never named", () => {
		show([approval("a", { input: undefined, title: "git push origin ma…" })]);
		expect(heading()).toBe("Allow Bash?");
	});

	test.each([
		["1", {}, ["allow", "a", false]],
		["2", {}, ["allow", "a", true]],
		["3", {}, ["deny", "a", "", []]],
		["Enter", primary, ["allow", "a", false]],
	])("%s answers it from the empty box, and the box keeps the focus", async (key, mods, call) => {
		show([approval("a")]);
		later();
		expect(press(key, mods).defaultPrevented).toBe(true);
		await settle();
		expect(calls).toEqual([call]);
		expect(document.activeElement).toBe(box());
	});

	test("keys are deaf right after it appears, while a key repeats, and while a word is composed", () => {
		show([approval("a")]);
		later(299);
		press("1");
		press("Enter", primary);
		later();
		press("1", { repeat: true });
		press("1", { isComposing: true });
		press("1", { keyCode: 229 });
		press("Escape");
		press("1", { altKey: true });
		press("1", primary);
		expect(calls).toEqual([]);
	});

	test("a key pressed outside this chat, in a hidden tab, or in another field answers nothing", () => {
		show([approval("a")]);
		later();
		press("1", {}, document.body);
		const field = document.createElement("input");
		document.querySelector("[data-chat]").append(field);
		press("1", {}, field);
		document.querySelector("[data-chat]").style.visibility = "hidden";
		press("1");
		expect(calls).toEqual([]);
	});

	test("2 does nothing where no session grant is offered", () => {
		show([approval("a", { always: false })]);
		later();
		press("2");
		expect(calls).toEqual([]);
		expect(button("Allow for this session")).toBeUndefined();
	});

	test("with words in the box the digits are text", () => {
		show([approval("a")]);
		later();
		type("do not");
		expect(press("1").defaultPrevented).toBe(false);
		expect(calls).toEqual([]);
	});

	test("words written after it appeared are the reason of a no, and the send button says so", async () => {
		show([approval("a")]);
		later();
		type("use the other remote");
		expect(document.querySelector("button.send").title).toContain("reason");
		// The key that allows never sends them as a no, nor allows.
		press("Enter", primary);
		expect(calls).toEqual([]);
		press("Enter");
		await settle();
		expect(calls).toEqual([["deny", "a", "use the other remote", []]]);
		expect(sent).toEqual([]);
	});

	// Judged 2027-01-01: "yes, go ahead" denied the call, with those words as the reason.
	test("a written yes allows, and one that says more is not sent at all", async () => {
		show([approval("a")]);
		later();
		type("yes, go ahead");
		expect(document.querySelector("button.send").title).toContain("press Allow");
		press("Enter");
		await settle();
		expect([calls, sent, box().value]).toEqual([[], [], "yes, go ahead"]);
		type("yes");
		press("Enter");
		await settle();
		expect(calls).toEqual([["allow", "a", false]]);
	});

	test("an empty box under a card does not say that Enter queues", () => {
		show([approval("a")]);
		const under = () => document.querySelector(".under").textContent.trim();
		expect(under()).toBe("Esc stops");
		expect(document.querySelector("textarea").placeholder).toBe("Or say no and why");
		type("no");
		expect(under()).toContain("reason");
	});

	test("a draft begun before it keeps queueing, and the box says so", async () => {
		show([approval("a")], { draft: "and then the docs" });
		later();
		expect(document.querySelector("button.send").title).toContain("queue");
		press("Enter");
		await settle();
		expect(sent).toEqual(["and then the docs"]);
		expect(calls).toEqual([]);
		// Once the box was emptied, what is written next is an answer again.
		type("no, stop");
		press("Enter");
		await settle();
		expect(calls).toEqual([["deny", "a", "no, stop", []]]);
	});

	test("an engine with no reason field says the words follow", () => {
		show([approval("a", { takes_reason: false })]);
		expect(document.body.textContent).toContain("Claude Code takes no reason");
		type("x");
		expect(document.querySelector("button.send").title).toContain("next message");
	});

	test("several wait in order, one at a time, with their place", () => {
		show([approval("first"), approval("second")]);
		expect(heading()).toBe("Push first to origin?");
		expect(document.body.textContent).toContain("1 of 2");
		expect(document.querySelectorAll("[data-card]")).toHaveLength(1);
		later();
		press("1");
		expect(calls).toEqual([["allow", "first", false]]);
	});

	test("a plan is approved or sent back with words: 3 only moves to the box", async () => {
		show([approval("p", { tool: "ExitPlanMode", input: { plan: "1. read\n2. write" }, rules: [] })]);
		later();
		expect(heading()).toBe("Go ahead with this plan?");
		press("3");
		expect(calls).toEqual([]);
		type("skip the second step");
		press("Enter");
		await settle();
		expect(calls).toEqual([["deny", "p", "skip the second step", []]]);
	});
});

const edit = (lines) =>
	approval("a", {
		tool: "Write",
		input: { file_path: "/w/a.ts", content: Array.from({ length: lines }, (_, i) => `line ${i}`).join("\n") },
	});

describe("what is not all on screen", () => {
	test.each([
		["a diff over 400 lines", edit(450), "Show all 450 lines", "Allow without seeing 50 lines", "line 449"],
		[
			"a long command",
			approval("a", { input: { command: `echo ${"x".repeat(700)}; rm -rf /` } }),
			"Show all of it",
			"Allow without seeing all of it",
			"rm -rf /",
		],
	])("%s is not allowed by a key until it was opened", async (_, ask, show_, label, end) => {
		show([ask]);
		later();
		const shown = () => document.querySelector("[data-card]").textContent;
		const thing = () => document.querySelector("[data-card] .thing").textContent;
		expect(thing()).not.toContain(end);
		expect(button(label)).toBeDefined();
		expect(button("Allow for this session").disabled).toBe(true);
		for (const [key, mods] of [
			["1", {}],
			["2", {}],
			["Enter", primary],
		])
			expect(press(key, mods).defaultPrevented).toBe(true);
		expect(calls).toEqual([]);
		button(show_).click();
		flushSync();
		expect(thing()).toContain(end);
		expect(shown()).not.toContain(label);
		press("1");
		expect(calls).toEqual([["allow", "a", false]]);
	});

	test("allowing it unseen is the button that says so", () => {
		show([edit(401)]);
		later();
		button("Allow without seeing 1 line").click();
		expect(calls).toEqual([["allow", "a", false]]);
	});

	test("a plan of which only the beginning is held says so and opens its file", () => {
		const plan = { tool: "bash", plan: "# Start", plan_partial: true, plan_file: "/x/plan.md", rules: [] };
		show([approval("p", plan)]);
		later();
		expect(document.body.textContent).toContain("only the beginning of the plan");
		press("1");
		press("Enter", primary);
		expect(calls).toEqual([]);
		button("Open the plan file").click();
		flushSync();
		press("1");
		expect(calls).toEqual([
			["open", "/x/plan.md"],
			["allow", "p", false],
		]);
	});
});

describe("a question above the box", () => {
	test("the last of several answered by key still waits for the confirmation", async () => {
		show([question(one("a"), one("b"))]);
		later();
		press("1");
		press("2");
		await settle();
		expect(calls).toEqual([]);
		expect(document.body.textContent).toContain("Check your answers");
	});

	test("one question with one choice answers on its key", async () => {
		show([question(one("db"))]);
		later(100);
		press("2");
		expect(calls).toEqual([]);
		later();
		press("2");
		await settle();
		expect(calls).toEqual([["reply", "q", { db: ["db-no"] }]]);
	});

	test("words written in the box are the answer", async () => {
		show([question(one("db"))]);
		later();
		type("MariaDB");
		press("Enter");
		await settle();
		expect(calls).toEqual([["reply", "q", { db: ["MariaDB"] }]]);
	});

	test("several questions are one form: place, back, several choices, one confirmation", async () => {
		show([question(one("a"), one("b", true), one("c"))]);
		later();
		expect(document.body.textContent).toContain("1 of 3");
		press("1");
		expect(document.body.textContent).toContain("2 of 3");
		press("1");
		press("2");
		press("Enter", primary);
		await settle();
		expect(document.body.textContent).toContain("3 of 3");
		press("ArrowLeft");
		expect(document.body.textContent).toContain("2 of 3");
		expect([...document.querySelectorAll("[aria-pressed=true]")]).toHaveLength(2);
		press("Enter", primary);
		await settle();
		type("my own");
		press("Enter");
		await settle();
		expect(document.body.textContent).toContain("Check your answers");
		expect(calls).toEqual([]);
		press("Enter", primary);
		await settle();
		expect(calls).toEqual([["reply", "q", { a: ["a-yes"], b: ["b-yes", "b-no"], c: ["my own"] }]]);
	});
});
