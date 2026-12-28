// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The text of a message as the chat draws it while it streams: the same HTML the whole text would give, only the open
 * block parsed again, and nothing an agent writes reaches the page as markup.
 */
import { describe, expect, test } from "bun:test";
import { renderReply } from "#lib/viewers/markdown.ts";
import { safeBlocks } from "./blocks.ts";

const DOC =
	"# Title\n\nFirst paragraph with `code`.\n\n- one\n- two\n\n```ts\nconst a = 1;\n```\n\nSee [docs](https://x.dev).\n";

describe("safeBlocks", () => {
	test("at every prefix it equals rendering the whole text", () => {
		const blocks = safeBlocks();
		for (let i = 1; i <= DOC.length; i++) {
			const text = DOC.slice(0, i);
			expect(blocks(text).join("")).toBe(renderReply(text));
		}
	});

	test("closed blocks keep their string, so their nodes are left alone", () => {
		const blocks = safeBlocks();
		const before = blocks("para one\n\npara two");
		const after = blocks("para one\n\npara two grows");
		expect(after[0]).toBe(before[0]!);
		expect(after).toHaveLength(2);
	});

	test("raw HTML shows as text, images are dropped, only web links work", () => {
		const html = safeBlocks()(
			'<img src=x onerror=alert(1)>\n\n![a](https://evil/p.png)\n\n[x](javascript:alert(1)) <b style="x">b</b>',
		).join("");
		expect(html).not.toMatch(/<img|<b |href="javascript/i);
		expect(html).toContain("&lt;img");
	});

	test("a reference definition that rewrites earlier blocks still renders like the whole text", () => {
		const blocks = safeBlocks();
		blocks("[a] says hi\n\nmore");
		const text = "[a] says hi\n\nmore\n\n[a]: https://x.dev\n";
		expect(blocks(text).join("")).toBe(renderReply(text));
	});
});
