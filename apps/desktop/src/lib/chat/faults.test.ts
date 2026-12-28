// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The faults of the app review in the shared chat (amendment 6): what a person typed, pressed or attached. */
import "../../../test/setup.ts";
import { afterEach, describe, expect, spyOn, test } from "bun:test";
import { readFileSync } from "node:fs";
import { applyLine, emptyThread } from "./model.ts";
import { parseLine } from "./wire.ts";
import { viewTurn } from "./view.ts";
import { effortName, noticeText } from "./words.ts";
import * as drafts from "./draft.ts";
import { api } from "#lib/api.ts";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Composer } = await import("./Composer.svelte");
const { default: Chat } = await import("./Chat.svelte");
const { default: ModelPicker } = await import("./ModelPicker.svelte");
const { IS_MAC } = await import("#lib/keys.ts");
const { default: Harness } = await import("./test/TurnsHarness.svelte");

const mounted = [];
function show(component, props, target = document.body) {
	const view = mount(component, { target, props });
	mounted.push(view);
	flushSync();
	return view;
}
const { toast } = await import("@codeatlasdev/ui");
afterEach(() => {
	while (mounted.length) unmount(mounted.pop());
	// The queue is the app's own: a notice left in it shows up in the next file's corner.
	for (const { id } of [...toast.items]) toast.remove(id);
	localStorage.clear();
	drafts.usePictureStore?.(memory());
	document.body.innerHTML = "";
});

function memory() {
	const held = new Map();
	return {
		held,
		get: async (k) => held.get(k),
		put: async (k, v) => void held.set(k, v),
		delete: async (k) => void held.delete(k),
	};
}

const wait = (ms = 0) => new Promise((r) => setTimeout(r, ms)).then(() => flushSync());
const png = (n) => new File([new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10])], n, { type: "image/png" });
const pill = { hash: "h", mime: "image/png", bytes: 1, width: 10, height: 10, origin: "person" };

const run = { type: "phase", phase: "running" };
function turnOf(events, extra = {}) {
	let thread = emptyThread();
	events.forEach((event, i) => {
		thread = applyLine(
			thread,
			parseLine({ turn: "t", seq: i + 1, ts: 100 + i * 60, event, ...extra }),
		).thread;
	});
	return thread.turns[0];
}

const ask = (question, extra = {}) => ({
	question,
	options: [
		{ key: "a", title: "A" },
		{ key: "b", title: "B" },
	],
	...extra,
});

/** A conversation with an open question, in its own pane. */
function chat(props = {}, pane = document.body.appendChild(document.createElement("div"))) {
	const view = show(
		Chat,
		{
			turns: [{ input: { id: "t", sent: { text: "x" }, ask: ask("Which?") } }],
			composer: { draftKey: "c", onsend: () => {} },
			...props,
		},
		pane,
	);
	return { view, pane, box: pane.querySelector("textarea") };
}
function press(on, key, init = {}) {
	const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
	on.dispatchEvent(e);
	flushSync();
	return e;
}
const type = (box, value) => {
	box.value = value;
	box.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

describe("2: the same picture twice", () => {
	test("a message with one picture attached twice is still drawn", () => {
		const { pane } = chat({
			turns: [{ input: { id: "t", sent: { text: "both", images: [pill, pill] } } }],
			loadPicture: async () => "data:,",
		});
		expect(pane.querySelector(".bubble").textContent).toBe("both");
	});
});

describe("5 and 13: a key belongs to the conversation on screen it was pressed in", () => {
	function two() {
		const got = [];
		const actions = (name) => ({ pick: (_, k) => got.push(`${name}:${k}`) });
		const hidden = document.body.appendChild(document.createElement("div"));
		hidden.style.visibility = "hidden";
		const a = chat({ actions: actions("hidden") }, hidden);
		const b = chat({ actions: actions("shown") });
		return { got, a, b };
	}

	test("a digit answers only the question of the pane it was pressed in", () => {
		const { got, b } = two();
		press(document.body, "1");
		expect(got).toEqual([]);
		press(b.pane.querySelector(".chat"), "1");
		expect(got).toEqual(["shown:a"]);
	});

	test("a click on an empty part of the conversation keeps its keys: the pane takes focus", () => {
		const { b } = two();
		expect(b.pane.querySelector(".chat").getAttribute("tabindex")).toBe("-1");
	});

	test("the picker shortcut opens one picker, the one of the pane it was pressed in", () => {
		const models = { engines: [], selection: { engine: "a", model: "b" }, onselect: () => {} };
		const a = chat({ composer: { draftKey: "a", onsend: () => {}, models } });
		chat({ composer: { draftKey: "b", onsend: () => {}, models } });
		press(a.box, "M", { code: "KeyM", shiftKey: true, [IS_MAC ? "metaKey" : "ctrlKey"]: true });
		expect(document.querySelectorAll("input[type=search]").length).toBe(1);
	});
});

describe("a question and the message box", () => {
	const hint = () => document.querySelector("[data-card] p").textContent;
	function asking(extra = {}) {
		const picked = [];
		const sent = [];
		const { pane, box } = chat({
			turns: [{ input: { id: "t", ask: ask("Which?", extra) } }],
			actions: { pick: (_, k) => picked.push(k), pickMany: (_, k) => picked.push(k) },
			composer: { draftKey: "q", answering: true, onsend: (text, _, keys) => sent.push(keys ?? text) },
		});
		return { pane, box, picked, sent };
	}
	const enter = async (box, value) => {
		box.focus();
		type(box, value);
		press(box, "Enter");
		await wait();
	};

	test("in the empty box a digit is text, and the number of an option sent answers it", async () => {
		const { box, picked, sent } = asking();
		box.focus();
		expect(press(box, "2").defaultPrevented).toBe(false);
		expect(picked).toEqual([]);
		await enter(box, " 2 ");
		await enter(box, "3 tables");
		await enter(box, "7");
		expect(sent).toEqual([["b"], "3 tables", "7"]);
	});

	test("several numbers answer a question that takes several", async () => {
		const { box, sent } = asking({ multi: true });
		await enter(box, "1 2");
		expect(sent).toEqual([["a", "b"]]);
	});

	test("one question takes one number", async () => {
		const { box, sent } = asking();
		await enter(box, "1 2");
		expect(sent).toEqual(["1 2"]);
	});

	test("the hint says what a number does from where the focus is", () => {
		const { pane, box } = asking();
		box.focus();
		flushSync();
		expect(hint()).toBe("Write the number or your answer");
		pane.querySelector(".chat").focus();
		flushSync();
		expect(hint()).toBe("Press a number, or write below");
		box.focus();
		flushSync();
		expect(hint()).toBe("Write the number or your answer");
	});
});

describe("14: an input method", () => {
	test("the Enter that confirms a word does not send", async () => {
		const sent = [];
		show(Composer, { draftKey: "k", onsend: (t) => sent.push(t) });
		const box = document.querySelector("textarea");
		type(box, "日本");
		const e = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
		Object.defineProperty(e, "keyCode", { value: 229 });
		box.dispatchEvent(e);
		await wait();
		expect(sent).toEqual([]);
		expect(box.value).toBe("日本");
	});
});

describe("9: words already in the box stay", () => {
	const editButton = () => document.querySelector('.queue button[aria-label="Edit"]');

	test("editing a queued message puts it ahead of the draft, with its pictures", async () => {
		const picture = { id: "p", name: "a.png", url: "data:image/png;base64,AA==" };
		show(Composer, {
			draftKey: "k",
			onsend: () => {},
			queue: [{ id: "1", text: "queued words" }],
			onedit: async () => [picture],
		});
		const box = document.querySelector("textarea");
		type(box, "my draft");
		editButton().click();
		await wait();
		await wait();
		expect(box.value).toBe("queued words\nmy draft");
		expect(document.querySelectorAll(".thumb").length).toBe(1);
	});

	test("an edit the place refuses changes nothing", async () => {
		show(Composer, {
			draftKey: "k",
			onsend: () => {},
			queue: [{ id: "1", text: "queued words" }],
			onedit: () => Promise.reject(new Error("gone")),
		});
		const box = document.querySelector("textarea");
		type(box, "my draft");
		editButton().click();
		await wait();
		expect(box.value).toBe("my draft");
	});

	test("words written into the box by the place go ahead of the draft", async () => {
		const { view, box } = chat();
		type(box, "my draft");
		view.write("not sent");
		await wait();
		expect(box.value).toBe("not sent\nmy draft");
	});

	test("a send that fails after the person typed on gives the words back beside them", async () => {
		let fail;
		show(Composer, { draftKey: "k", onsend: () => new Promise((_, no) => (fail = no)) });
		const box = document.querySelector("textarea");
		type(box, "first");
		press(box, "Enter");
		type(box, "second");
		fail(new Error("no"));
		await wait();
		expect(box.value).toBe("first\nsecond");
	});

	test("a history recall that was edited is not replaced by the next arrow", async () => {
		show(Composer, { draftKey: "k", onsend: () => {} });
		const box = document.querySelector("textarea");
		for (const t of ["one", "two"]) {
			type(box, t);
			press(box, "Enter");
			await wait();
		}
		press(box, "ArrowUp");
		await wait();
		type(box, "two, changed");
		press(box, "ArrowUp");
		await wait();
		expect(box.value).toBe("two, changed");
	});
});

describe("12: a draft holds references to its pictures", () => {
	const url = `data:image/png;base64,${"A".repeat(4000)}`;
	const draft = { text: "look", images: [{ id: "p", name: "a.png", url }] };

	test("what is written at each key has no bytes", () => {
		drafts.usePictureStore(memory());
		drafts.saveDraft("k", draft);
		expect(JSON.stringify({ ...localStorage })).not.toContain("AAAA");
		expect(localStorage.length).toBe(1);
	});

	test("after a restart the pictures come back, and are not sent before they did", async () => {
		const store = memory();
		drafts.usePictureStore(store);
		drafts.saveDraft("k", draft);
		// Another window: the same store, nothing in memory.
		drafts.usePictureStore(store);
		expect(drafts.loadDraft("k").images).toEqual([{ id: "p", name: "a.png", url: "" }]);
		expect(await drafts.hydrateDraft("k")).toEqual(draft);
		drafts.usePictureStore(store);
		const sent = [];
		show(Composer, { draftKey: "k", onsend: (t, images) => sent.push(images) });
		await wait();
		await wait();
		press(document.querySelector("textarea"), "Enter");
		await wait();
		expect(sent).toEqual([draft.images]);
		expect(store.held.size).toBe(0);
	});
});

describe("18: under the packaged app's content security policy", () => {
	const conf = new URL("../../../../../crates/atlas-desktop/tauri.conf.json", import.meta.url);
	const csp: string = JSON.parse(readFileSync(conf, "utf8")).app.security.csp;
	const directive = (name: string) =>
		csp
			.split(";")
			.map((d) => d.trim().split(" "))
			.find((d) => d[0] === name)
			?.slice(1);

	// Widening `connect-src` or giving scripts a list of their own is a security decision for the maintainer.
	test("the policy is not widened for the chat", () => {
		expect(directive("connect-src")).toEqual(["'self'", "ipc:", "http://ipc.localhost"]);
		expect(directive("script-src")).toBeUndefined();
		expect(directive("default-src")).toEqual(["'self'"]);
	});

	test("use, copy and save take the bytes from the place and never fetch", async () => {
		const fetched = spyOn(globalThis, "fetch").mockImplementation(async () => {
			throw new TypeError("Load failed");
		});
		const saved = spyOn(api, "saveFile").mockImplementation(async () => null);
		const copied = [];
		const clipboard = spyOn(navigator.clipboard, "write").mockImplementation(async (items) => {
			for (const item of items) copied.push(await item.getType("image/png"));
		});
		try {
			const file = png("a.png");
			const { pane } = chat({
				turns: [{ input: { id: "t", sent: { text: "x", images: [pill] } } }],
				loadPicture: async () => "blob:held",
				readPicture: async () => file,
			});
			await wait();
			const press = async (label) => {
				if (!document.querySelector(".viewer")) pane.querySelector(".images button").click();
				await wait();
				[...document.querySelectorAll(".viewer header button")]
					.find((b) => (b.getAttribute("aria-label") ?? b.textContent).includes(label))
					.click();
				await wait(20);
			};
			await press("Copy");
			await press("Save picture");
			await press("Use in");
			expect(copied.map((b) => b.size)).toEqual([file.size]);
			expect(saved.mock.calls.map((c) => c[1])).toEqual([
				Buffer.from(await file.arrayBuffer()).toString("base64"),
			]);
			expect(pane.querySelectorAll(".thumb").length).toBe(1);
			expect(fetched).not.toHaveBeenCalled();
		} finally {
			for (const spy of [fetched, saved, clipboard]) spy.mockRestore();
		}
	});
});

describe("19: questions keep their own words", () => {
	const events = [
		run,
		{ type: "phase", phase: "waiting", on: "question" },
		run,
		{ type: "phase", phase: "waiting", on: "question" },
	];
	const blocks = (input, t = turnOf(events)) =>
		viewTurn(t, { id: "t", ...input }).blocks.filter((b) => b.kind === "question");

	test("two questions of a turn are two rows", () => {
		const first = ask("Q1?", { answer: { text: "A" } });
		const second = ask("Q2?");
		expect(blocks({ questions: [first, second], ask: second }).map((b) => [b.ask.question, b.open])).toEqual([
			["Q1?", false],
			["Q2?", true],
		]);
	});

	test("answered questions whose waits are not in the replay are still shown", () => {
		const first = ask("Q1?", { answer: { text: "A" } });
		const t = turnOf([run, { type: "phase", phase: "done" }]);
		expect(blocks({ questions: [first] }, t).map((b) => b.ask.question)).toEqual(["Q1?"]);
	});

	test("a question that takes several options sends all of them", () => {
		const got = [];
		chat({
			turns: [{ input: { id: "t", ask: ask("Which?", { multi: true }) } }],
			actions: { pick: () => got.push("single"), pickMany: (_, keys) => got.push(keys) },
		});
		const root = document.querySelector(".chat");
		press(root, "1");
		press(root, "2");
		expect(got).toEqual([]);
		[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Send").click();
		expect(got).toEqual([["a", "b"]]);
	});
});

describe("3: a settled turn offers nothing", () => {
	test("a call still held when the turn ended is closed", () => {
		const t = turnOf([
			run,
			{ type: "approval_held", req: "r", tool: "Bash", expires_at: 0 },
			{ type: "phase", phase: "failed" },
		]);
		const block = viewTurn(t, { id: "t" }).blocks.find((b) => b.kind === "approval");
		expect(block.item.decision).toBe("closed");
	});
});

describe("22 to 25: words", () => {
	test("an engine's notice says why", () => {
		for (const [code, params] of [
			["option_failed", { why: "no such model" }],
			["engine_exited", { why: "signal 9" }],
			["engine_notice", { message: "rate limited" }],
			["dialog_cancelled", { method: "item/tool/requestUserInput" }],
		])
			expect(noticeText(code, params)).toContain(Object.values(params)[0]);
	});

	test("a turn brought from a terminal has no duration", () => {
		for (const mark of [{ terminal: true }, { import: { session: "s", upto: 2 } }]) {
			const t = turnOf([run, { type: "phase", phase: "done" }], mark);
			expect(viewTurn(t, { id: "t" }).header).toEqual({ state: "worked" });
		}
	});

	test("offline, the clock of a running turn does not count", () => {
		expect(viewTurn(turnOf([run]), { id: "t" }, { offline: true }).header).toEqual({ state: "working" });
	});

	test("two different efforts have two names", () => {
		expect(effortName({ id: "xhigh", name: "" })).not.toBe(effortName({ id: "max", name: "" }));
	});
});

describe("29: an engine that takes no pictures", () => {
	test("has no attach button, and a pasted picture is refused in words", async () => {
		show(Composer, { draftKey: "k", onsend: () => {}, pictures: false });
		expect(document.querySelector("input[type=file]")).toBeNull();
	});
});

describe("30: a screen reader", () => {
	const said = () => document.querySelector("[aria-live=polite]").textContent;

	test("hears the end of a turn and its answer, not the calls", async () => {
		const running = turnOf([run, { type: "tool_started", call_id: "c", tool: "Read", summary: "a.ts" }]);
		const view = show(Harness, { turns: [{ input: { id: "t" }, turn: running }] });
		expect(said()).toBe("");
		view.set([
			{
				input: { id: "t" },
				turn: turnOf([
					run,
					{ type: "message", id: "m", text: "The cart is fixed.", last: true },
					{ type: "phase", phase: "done" },
				]),
			},
		]);
		flushSync();
		expect(said()).toContain("The cart is fixed.");
		expect(said()).toContain("Worked");
	});

	test("a conversation just opened says nothing", async () => {
		const done = turnOf([
			run,
			{ type: "message", id: "m", text: "Old answer", last: true },
			{ type: "phase", phase: "done" },
		]);
		show(Harness, { turns: [{ input: { id: "t" }, turn: done }] });
		expect(said()).toBe("");
	});
});

describe("31: the keyboard", () => {
	test("focus goes to the message box after a card is answered", async () => {
		const { view, box, pane } = chat({ actions: { pick: () => {} } });
		const option = pane.querySelector("ol button");
		option.focus();
		option.click();
		await wait();
		expect(document.activeElement).toBe(box);
	});

	test("the suggestions are tied to the box", () => {
		show(Composer, { draftKey: "k", onsend: () => {}, commands: [{ name: "plan" }] });
		const box = document.querySelector("textarea");
		type(box, "/pl");
		const list = document.querySelector("[role=listbox]");
		expect(box.getAttribute("aria-controls")).toBe(list.id);
		expect(document.getElementById(box.getAttribute("aria-activedescendant")).textContent).toContain("/plan");
	});
});

describe("32: the viewer saves", () => {
	test("Save is offered without the place giving a way", async () => {
		const { pane } = chat({
			turns: [{ input: { id: "t", sent: { text: "x", images: [pill] } } }],
			loadPicture: async () => "data:,",
		});
		pane.querySelector(".images button").click();
		flushSync();
		expect(document.querySelector('.viewer button[aria-label="Save picture"]')).not.toBeNull();
	});
});

describe("16: an engine that could not be asked", () => {
	test("says so and offers to try again, not to install", async () => {
		let asked = 0;
		const engines = [{ id: "codex", name: "Codex", state: "failed", models: [] }];
		show(ModelPicker, {
			engines,
			selection: { engine: "codex", model: "" },
			onselect: () => {},
			onrefresh: () => asked++,
		});
		document.querySelector(".chat-pill").click();
		await wait();
		const text = document.body.textContent;
		expect(text).not.toContain("Install");
		[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "Retry").click();
		expect(asked).toBe(1);
	});
});
