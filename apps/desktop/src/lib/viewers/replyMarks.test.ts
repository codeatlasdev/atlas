// @ts-nocheck bun test runtime types are not part of the app tsconfig
// What an agent writes besides plain markdown. Reported 2027-01-01: a `<completion-audit>` block was one run-on
// paragraph with its marks showing.
import { describe, expect, test } from "bun:test";
import { safeBlocks } from "#lib/chat/blocks.ts";
import { filesOf } from "#lib/chat/view.ts";
import { renderReply } from "./markdown.ts";

const page = (text) => {
	const node = document.createElement("div");
	node.innerHTML = renderReply(text);
	return node;
};
const said = (node) => node.textContent.replace(/\s+/g, " ").trim();

const AUDIT = `Ready.

<completion-audit>
skipped: undo a turn; \`channels\` on the phone
failed: none
needs_user: merge the PR, then release
status: INCOMPLETE
</completion-audit>

After.`;

describe("a block in a tag of its own", () => {
	test("its lines are rows, and what follows it is not in it", () => {
		const node = page(AUDIT);
		const block = node.querySelector(".tagged");
		expect(block.querySelector(".tagged-title").textContent).toBe("Completion audit");
		expect([...block.querySelectorAll("dt")].map((d) => d.textContent)).toEqual([
			"Skipped",
			"Failed",
			"Needs user",
			"Status",
		]);
		expect([...block.querySelectorAll("dd li")].map((d) => d.textContent)).toEqual([
			"undo a turn",
			"channels on the phone",
		]);
		expect(block.querySelector(".pill").textContent).toBe("INCOMPLETE");
		expect(said(node)).not.toContain("<");
		expect(block.nextElementSibling.textContent).toBe("After.");
	});

	test("with words inside it is markdown; in the middle of a sentence, and a page's own tag, it stays as written", () => {
		const block = page("<plan>\n\n- **one**\n- two\n\n</plan>").querySelector(".tagged");
		expect(block.querySelectorAll("li")).toHaveLength(2);
		expect(block.querySelector("strong").textContent).toBe("one");
		for (const text of [
			"Use <my-tag> here",
			"<div>\nx\n</div>",
			"`<plan>`",
			"```\n<plan>\na: b\n</plan>\n```",
		]) {
			const node = page(text);
			expect(node.querySelector(".tagged")).toBeNull();
			expect(node.textContent).toContain("<");
		}
	});
});

describe("folds, callouts, shapes", () => {
	test("a fold is closed, draws its inside, and may hold another", () => {
		const node = page(
			"<details>\n<summary>The **log**</summary>\n\n- a\n\n<details><summary>in</summary>\n\nb\n\n</details>\n\n</details>\n\nafter",
		);
		const [outer, inner] = node.querySelectorAll("details");
		expect([outer.open, outer.querySelector("summary").textContent]).toEqual([false, "The log"]);
		expect(outer.contains(inner)).toBe(true);
		expect(outer.querySelectorAll("li")).toHaveLength(1);
		expect(node.lastElementChild.textContent).toBe("after");
	});

	test("a callout says its kind; a plain quote stays one", () => {
		const note = page("> [!WARNING]\n> Nothing **was** published.").querySelector(".callout");
		expect([note.dataset.kind, said(note)]).toEqual(["warning", "WarningNothing was published."]);
		expect(page("> [!OTHER] x").querySelector("blockquote")).not.toBeNull();
	});

	test("tags that only shape words are drawn, in a table too", () => {
		const node = page("<kbd>Cmd</kbd> H<sub>2</sub>O\n\n| a |\n|---|\n| one<br>two |");
		expect(node.querySelector("kbd").textContent).toBe("Cmd");
		expect(node.querySelectorAll("sub, td br")).toHaveLength(2);
	});
});

test("formulas are found, money and code are left alone", () => {
	const tex = (text) => [...page(text).querySelectorAll(".formula")].map((f) => f.dataset.tex);
	expect(tex("so $O(n \\log n)$ and \\(x^2\\) and $$a+b$$")).toEqual(["O(n \\log n)", "x^2", "a+b"]);
	expect(tex("$$\n\\frac{n}{2}\n$$")).toEqual(["\\frac{n}{2}"]);
	for (const text of ["from $5 to $10", "R$10 and R$20", "$ 5 $", "`$a$`", "echo $HOME and $PATH"])
		expect([text, tex(text)]).toEqual([text, []]);
});

test("nothing an agent writes becomes markup or an address", () => {
	const hostile = [
		'<img src=x onerror="alert(1)">',
		"<script>alert(1)</script>",
		'<kbd onclick="alert(1)">x</kbd>',
		'<details ontoggle="alert(1)" open><summary>x</summary>y</details>',
		'<details><summary><img src=x onerror=alert(1)></summary><iframe src="//a"></iframe></details>',
		"<plan>\n<img src=x onerror=alert(1)>\nkey: <b onclick=x>\n</plan>",
		"<plan>\nkey: [x](javascript:alert(1)); <svg onload=alert(1)>\n</plan>",
		'$"><img src=x onerror=alert(1)>$ $$"onload="x$$',
		'> [!NOTE]\n> <object data="x"></object>',
		'```mermaid\n"><img src=x onerror=alert(1)>\n```',
	].map(page);
	for (const node of hostile) {
		expect(node.querySelector("img, script, iframe, object, svg[onload], a[href^=javascript]")).toBeNull();
		for (const el of node.querySelectorAll("*"))
			expect([...el.attributes].map((a) => a.name).filter((n) => n.startsWith("on"))).toEqual([]);
	}
});

test("while it is written, every step draws what the whole text so far gives", () => {
	const text = `${AUDIT}\n\n> [!TIP]\n> x\n\n<details><summary>a</summary>\n\nb $x$\n\n</details>\n\n$$\na\n$$\n\nend`;
	const blocks = safeBlocks();
	for (let i = 1; i <= text.length; i++) {
		const now = text.slice(0, i);
		expect(blocks(now).join("")).toBe(renderReply(now));
	}
	// The card stands from its first line on: no raw marks flash by.
	expect(page(AUDIT.slice(0, AUDIT.indexOf("failed"))).querySelector(".tagged dd")).not.toBeNull();
});

// The same report: the result card listed `agent://FoldersChannels` as a changed file.
test("a note to another agent is not a changed file", () => {
	const wrote = (path) => ({ status: "ok", files: [{ path, op: "edited", added: 9 }] });
	expect(
		filesOf(["agent://Folders", "local://plan.md", "src/a.ts", "C:\\b.ts"].map(wrote)).map((f) => f.path),
	).toEqual(["src/a.ts", "C:\\b.ts"]);
});
