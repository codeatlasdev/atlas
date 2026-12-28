// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** Find, quote, the keys, paths as links, and a long answer that keeps its start. */
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import * as fx from "./fixtures.ts";
import { createRows } from "./rows.ts";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("./test/TurnsHarness.svelte");
const { findRows, quoted } = await import("./find.ts");
const { linkPaths } = await import("./paths.ts");

let view;
const held = [globalThis.ClipboardItem, Object.getOwnPropertyDescriptor(navigator, "clipboard")];
afterEach(() => {
	globalThis.ClipboardItem = held[0];
	if (held[1]) Object.defineProperty(navigator, "clipboard", held[1]);
	else delete navigator.clipboard;
	if (view) unmount(view);
	view = undefined;
	document.body.innerHTML = "";
});

const turn = (id, ask, answer) => ({
	input: { id, sent: { text: ask } },
	events: [fx.running, fx.say("m", answer, true), fx.done],
});

test("find reaches rows that are not drawn, through emphasis marks", () => {
	const turns = fx.turns(
		turn("a", "where is the Coupon?", "It is applied **before** tax."),
		...Array.from({ length: 200 }, (_, i) => turn(`t${i}`, "x", "y")),
	);
	const rows = createRows()(turns, {});
	expect(findRows(rows, "coupon")).toEqual(["a:sent"]);
	expect(findRows(rows, "applied before tax")).toEqual(["a:m:m"]);
	expect(findRows(rows, "  ")).toEqual([]);
});

const key = (target, init) => {
	const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
	target.dispatchEvent(event);
	flushSync();
	return event;
};

test("⌘F in the chat opens find, which counts the matches and Escape closes", async () => {
	view = mount(Harness, {
		target: document.body,
		props: { turns: fx.turns(turn("a", "apple pie", "an apple"), turn("b", "pear", "no")) },
	});
	flushSync();
	const chat = document.querySelector("[data-chat]");
	expect(key(chat, { key: "f", code: "KeyF", metaKey: true }).defaultPrevented).toBe(true);
	const input = document.querySelector("[role=search] input");
	input.value = "apple";
	input.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	expect(document.querySelector("[role=search] .count").textContent).toBe("2 of 2");
	key(input, { key: "Enter" });
	expect(document.querySelector("[role=search] .count").textContent).toBe("1 of 2");
	key(input, { key: "Escape" });
	expect(document.querySelector("[role=search]")).toBeNull();
});

test("⌥⌘C copies the last answer", () => {
	const wrote = [];
	Object.defineProperty(navigator, "clipboard", {
		configurable: true,
		value: { writeText: async (t) => void wrote.push(t) },
	});
	delete globalThis.ClipboardItem;
	view = mount(Harness, {
		target: document.body,
		props: { turns: fx.turns(turn("a", "one", "first"), turn("b", "two", "last one")) },
	});
	flushSync();
	key(document.querySelector("textarea"), { key: "ç", code: "KeyC", metaKey: true, altKey: true });
	expect(wrote).toEqual(["last one"]);
});

test("selected words of an answer go to the box as a quote, after what is written", async () => {
	view = mount(Harness, {
		target: document.body,
		props: { turns: fx.turns(turn("a", "q", "quote me please")) },
	});
	flushSync();
	const box = document.querySelector("textarea");
	box.value = "my draft";
	box.dispatchEvent(new Event("input", { bubbles: true }));
	const text = document.querySelector(".md-result p").firstChild;
	const range = document.createRange();
	range.setStart(text, 0);
	range.setEnd(text, 8);
	range.getClientRects = () => [{ right: 50, bottom: 20 }];
	getSelection().removeAllRanges();
	getSelection().addRange(range);
	document.dispatchEvent(new Event("selectionchange"));
	flushSync();
	document.querySelector("button.quote").click();
	await Bun.sleep(0);
	flushSync();
	expect(box.value).toBe("my draft\n\n> quote me\n\n");
	expect(quoted("a\n\nb")).toBe("> a\n>\n> b");
});

test("only a path of the worktree becomes a link, and opens at its line", () => {
	const opened = [];
	const node = document.createElement("div");
	node.innerHTML =
		"<p><code>src/a.ts:12</code> and /w/src/a.ts. Not src/nope.ts, nor readme. <a href='https://x/src/a.ts'>src/a.ts</a></p><pre><code>src/a.ts</code></pre>";
	const before = node.textContent;
	linkPaths(node, {
		list: () => ["src/a.ts", "readme"],
		root: () => "/w",
		open: (p, l) => opened.push([p, l]),
	});
	const links = [...node.querySelectorAll("a[data-path]")];
	expect(links.map((a) => a.textContent)).toEqual(["src/a.ts:12", "/w/src/a.ts"]);
	expect(node.textContent).toBe(before);
	for (const a of links) a.click();
	expect(opened).toEqual([
		["src/a.ts", 12],
		["src/a.ts", undefined],
	]);
});

/** A scroller of 400 px; the answer's row starts `answerAt` px into the content. */
function scroller(answerAt) {
	view = mount(Harness, {
		target: document.body,
		props: { turns: fx.turns({ input: { id: "a", sent: { text: "x" } }, events: [fx.running] }) },
	});
	flushSync();
	const el = document.querySelector("[role=log]");
	const size = { height: 400, top: 0 };
	Object.defineProperty(el, "scrollHeight", { get: () => size.height });
	Object.defineProperty(el, "clientHeight", { get: () => 400 });
	Object.defineProperty(el, "scrollTop", {
		get: () => size.top,
		set: (v) => (size.top = Math.max(0, Math.min(v, size.height - 400))),
	});
	const rect = Element.prototype.getBoundingClientRect;
	Element.prototype.getBoundingClientRect = function () {
		return { top: this.dataset?.key === "a:m:m" ? answerAt - size.top : 0 };
	};
	const say = (text, height) => {
		size.height = height;
		view.set(fx.turns({ input: { id: "a", sent: { text: "x" } }, events: [fx.running, fx.say("m", text)] }));
		flushSync();
		el.dispatchEvent(new Event("scroll"));
		flushSync();
	};
	return { size, say, restore: () => (Element.prototype.getBoundingClientRect = rect) };
}

test("a long answer is followed until its first line reaches the top, then the reader stays", () => {
	const { size, say, restore } = scroller(300);
	try {
		say("a", 600);
		expect(size.top).toBe(200);
		say("a b", 900);
		expect(size.top).toBe(300);
		say("a b c", 1400);
		expect(size.top).toBe(300);
		// Back at the end by hand: followed again, never pulled back to the start.
		size.top = 1000;
		document.querySelector("[role=log]").dispatchEvent(new Event("scroll"));
		say("a b c d", 1600);
		expect(size.top).toBe(1200);
	} finally {
		restore();
	}
});

test("a message sent from the start of a long answer brings the thread back to the end, and it is followed", async () => {
	const { size, say, restore } = scroller(300);
	try {
		say("a b c", 1400);
		expect(size.top).toBe(300);
		const box = document.querySelector("textarea");
		box.value = "and now the tests";
		box.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
		box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
		await Bun.sleep(0);
		flushSync();
		expect(size.top).toBe(1000);
		// What the message starts is followed too: its row, then the work under it.
		say("a b c", 1500);
		expect(size.top).toBe(1100);
	} finally {
		restore();
	}
});

// Seen in the app on 2026-12-28, 980x620: the card arrived scrolled to its end, "Trust this folder" in reach and what
// the folder runs above the view.
test("a trust card taller than the view starts at its top", () => {
	const { size, restore } = scroller(300);
	const rect = Element.prototype.getBoundingClientRect;
	Element.prototype.getBoundingClientRect = function () {
		return { top: this.dataset?.key === "a:trust" ? 60 - size.top : 0 };
	};
	try {
		size.height = 1400;
		const runs = [{ kind: "hook", name: "PreToolUse", command: "./x.sh" }];
		view.set([{ input: { id: "a", sent: { text: "x" }, trust: { folder: "/p", runs } } }]);
		flushSync();
		document.querySelector("[role=log]").dispatchEvent(new Event("scroll"));
		flushSync();
		expect(document.querySelector('[data-key="a:trust"]')).not.toBeNull();
		expect(size.top).toBe(60);
	} finally {
		Element.prototype.getBoundingClientRect = rect;
		restore();
	}
});
