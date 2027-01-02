// @ts-nocheck bun test runtime types are not part of the site tsconfig
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { SITE } from "../data/site";
import { indexOrder, llmsFull, llmsTxt, markdownPath, type LlmsGroup } from "./llms";
import { withIndex } from "./markdown";

const root = join(import.meta.dir, "../../..");
const INTRO = readFileSync(join(root, "site/src/data/llms-intro.md"), "utf8");
const GROUPS: LlmsGroup[] = [
	{ title: "Start here", items: [{ slug: "introduction", title: "Introduction", description: "What Atlas is." }, { slug: "local-urls", title: "Local URLs" }] },
	{ title: "Empty", items: [] },
	{ title: "Reference", items: [{ slug: "cli", title: "CLI", description: "Commands." }] },
	{ title: "Project", items: [{ slug: "contributing", title: "Contributing" }, { slug: "labels", title: "Labels" }] },
];
/** The real docs, as the site builds the index. */
const nav = JSON.parse(readFileSync(join(root, "docs/_nav.json"), "utf8")) as { title: string; items: string[] }[];
const front = (slug: string, key: string) => readFileSync(join(root, "docs", `${slug}.md`), "utf8").match(new RegExp(`^${key}: "?(.*?)"?$`, "m"))?.[1];
const REAL: LlmsGroup[] = nav.map((g) => ({ title: g.title, items: g.items.map((slug) => ({ slug, title: front(slug, "title") ?? slug, description: front(slug, "description") })) }));

test("llms.txt: what an agent needs first, the most asked pages, then the groups, every page a .md link", () => {
	const t = llmsTxt(GROUPS, "en", INTRO);
	expect(t.startsWith("# Atlas\n\n> Atlas is ")).toBe(true);
	const order = ["### Rules for agents", "## Most asked\n\n- [Local URLs](https://atlas.codeatlas.com.br/docs/local-urls.md)", "## Start here\n\n- [Introduction](https://atlas.codeatlas.com.br/docs/introduction.md): What Atlas is.", "## Reference", "## Project\n\n- [Contributing]", "## More"].map((x) => t.indexOf(x));
	expect(order).toEqual([...order].sort((a, b) => a - b));
	expect(order[0]).toBeGreaterThan(0);
	expect(t).not.toContain("## Empty");
	expect(t).not.toContain("labels.md");
	expect(t.split("/docs/local-urls.md)").length).toBe(2);
});

// Some agents cut a file at 14,000 characters, and what is past the cut is never seen (docs/site.md, "For agents").
test("the real llms.txt fits what the smallest reader keeps, and every entry says what the page holds", () => {
	const t = llmsTxt(REAL, "en", INTRO);
	expect(t.length).toBeLessThan(12_000);
	expect(t.indexOf("## Most asked")).toBeLessThan(6_000);
	for (const d of indexOrder(REAL)) expect(d.description, d.slug).toBeTruthy();
});

test("the install lines of the introduction are the ones the site shows", () => {
	expect(INTRO).toContain(`\`${SITE.install}\``);
	expect(INTRO).toContain(`\`${SITE.installWindows}\``);
});

test("the Portuguese index links the pt-BR .md files and points back to the English one", () => {
	const t = llmsTxt([{ title: "Start here", items: [{ slug: "getting-started", title: "Primeiros passos" }] }], "pt-BR", INTRO);
	expect(t).toContain("- [Primeiros passos](https://atlas.codeatlas.com.br/pt-br/docs/getting-started.md)");
	expect(t).toContain("https://atlas.codeatlas.com.br/llms.txt");
	expect(t).not.toContain("llms-full");
	expect(markdownPath("cli", "pt-BR")).toBe("/pt-br/docs/cli.md");
});

test("llms-full.txt: every page in the given order after a comment with its address", () => {
	const t = llmsFull([{ slug: "introduction", markdown: "# Introduction\n\nA.\n" }, { slug: "cli", markdown: "# CLI\n\nB.\n" }], INTRO);
	expect(t.indexOf("<!-- https://atlas.codeatlas.com.br/docs/introduction/ -->")).toBeLessThan(t.indexOf("<!-- https://atlas.codeatlas.com.br/docs/cli/ -->"));
	expect(t).toContain("# Introduction\n\nA.");
	expect(t.split("\n---\n").length).toBe(2);
});

test("a page an agent lands on says where the index is, before anything else", () => {
	expect(withIndex("# CLI\n").split("\n")[0]).toContain("https://atlas.codeatlas.com.br/llms.txt");
});
