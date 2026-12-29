// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** What each copy puts on the clipboard. */
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { toast } from "@codeatlasdev/ui";
import * as fx from "./fixtures.ts";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("./test/TurnsHarness.svelte");
const { answerCopy, conversationMarkdown, tableCopy } = await import("./copy.ts");

let view;
const held = [globalThis.ClipboardItem, Object.getOwnPropertyDescriptor(navigator, "clipboard")];
afterEach(() => {
	globalThis.ClipboardItem = held[0];
	if (held[1]) Object.defineProperty(navigator, "clipboard", held[1]);
	else delete navigator.clipboard;
	if (view) unmount(view);
	view = undefined;
	for (const { id } of [...toast.items]) toast.remove(id);
	document.body.innerHTML = "";
});

const MARKDOWN = `## Done

1. first
2. second
   - nested **bold**

- [x] shipped
- [ ] pending

See [the docs](https://a.dev/x) and [evil](javascript:alert(1)) <img src=x onerror=alert(1)>

\`\`\`ts
const a = 1 < 2;
\`\`\`

| Case | After |
|---|---|
| \`x\` | R$ 1 |`;

test("an answer goes as its markdown and as clean rich text", () => {
	const { plain, html } = answerCopy(MARKDOWN);
	expect(plain).toBe(MARKDOWN);
	const page = document.createElement("div");
	page.innerHTML = html;
	expect([...page.querySelectorAll("ol > li")].length).toBe(2);
	expect(page.querySelector("ol ul strong").textContent).toBe("bold");
	const boxes = [...page.querySelectorAll("ul > li")].map((li) => li.textContent.trim());
	expect(boxes).toContain("\u2611 shipped");
	expect(boxes).toContain("\u2610 pending");
	expect(page.querySelector("a").getAttribute("href")).toBe("https://a.dev/x");
	expect(page.querySelectorAll("a").length).toBe(1);
	expect(page.querySelector("pre code").textContent.trim()).toBe("const a = 1 < 2;");
	expect(page.querySelector("td code").textContent).toBe("x");
	expect(page.querySelector("img, button, input, script")).toBeNull();
	expect(html).not.toContain("class=");
});

test("the whole conversation is what both said, in order", () => {
	const turns = fx.turns(
		{
			input: { id: "a", sent: { text: "first ask" } },
			events: [fx.running, fx.say("m", "first answer", true), fx.done],
		},
		{
			input: { id: "b", sent: { text: "second ask" } },
			events: [fx.running, fx.say("n", "second answer", true), fx.done],
		},
	);
	expect(conversationMarkdown(turns)).toBe(
		"## You\n\nfirst ask\n\n## Answer\n\nfirst answer\n\n## You\n\nsecond ask\n\n## Answer\n\nsecond answer",
	);
});

test("a copied table keeps its links and none of the app's marks", () => {
	const page = document.createElement("div");
	page.innerHTML =
		'<table><tr><td align="right"><a data-path="src/a.ts" tabindex="0" role="link">src/a.ts</a></td><td><span class="x">1</span></td></tr></table>';
	expect(tableCopy(page.firstChild).html).toBe(
		'<table><tbody><tr><td align="right"><a>src/a.ts</a></td><td><span>1</span></td></tr></tbody></table>',
	);
});

/** What the page wrote, and whether it wrote inside the press. */
function clipboard() {
	const wrote = [];
	globalThis.ClipboardItem = class {
		constructor(parts) {
			this.parts = parts;
		}
	};
	Object.defineProperty(navigator, "clipboard", {
		configurable: true,
		value: {
			write: async ([item]) => void wrote.push(item.parts),
			writeText: async (text) => void wrote.push({ "text/plain": new Blob([text]) }),
		},
	});
	const read = async () =>
		Object.fromEntries(
			await Promise.all(Object.entries(wrote.at(-1)).map(async ([k, v]) => [k, await v.text()])),
		);
	return { wrote, read };
}

const opened = (text) => {
	view = mount(Harness, {
		target: document.body,
		props: {
			turns: fx.turns({
				input: { id: "a", sent: { text: "ask" } },
				events: [fx.running, fx.say("m", text, true), fx.done],
			}),
		},
	});
	flushSync();
};

test("the Copy under an answer writes both forms inside the press and says so", async () => {
	const { wrote, read } = clipboard();
	opened("**hi** there");
	const button = document.querySelector("[data-answer] button");
	button.click();
	// Nothing awaited before the write: WebKit refuses one made after the press.
	expect(wrote.length).toBe(1);
	const got = await read();
	expect(got["text/plain"]).toBe("**hi** there");
	expect(got["text/html"]).toBe("<p><strong>hi</strong> there</p>\n");
	await Bun.sleep(0);
	flushSync();
	expect(button.textContent).toContain("Copied");
});

test("an answer still being written has no row of actions", () => {
	view = mount(Harness, {
		target: document.body,
		props: { turns: fx.turns({ input: { id: "a" }, events: [fx.running, fx.say("m", "half")] }) },
	});
	flushSync();
	expect(document.querySelector("[data-answer]")).toBeNull();
});

test("a table is copied as tab-separated text and as a table; a code block as its code, and it wraps", async () => {
	const { read } = clipboard();
	opened("| a | b |\n|---|---|\n| **1** | [two](https://x.dev) |\n\n```sh\nls -la\n```");
	document.querySelector(".table-copy").click();
	const table = await read();
	expect(table["text/plain"]).toBe("a\tb\n1\ttwo");
	expect(table["text/html"]).toContain('<a href="https://x.dev">two</a>');
	expect(table["text/html"]).not.toContain("class=");
	document.querySelector(".code-copy").click();
	expect((await read())["text/plain"]).toBe("ls -la");
	expect(document.querySelector(".code-lang").textContent).toBe("sh");
	const wrap = document.querySelector(".code-wrap");
	wrap.click();
	expect(wrap.getAttribute("aria-pressed")).toBe("true");
	expect(wrap.closest(".code-block").classList.contains("wrapped")).toBe(true);
});
