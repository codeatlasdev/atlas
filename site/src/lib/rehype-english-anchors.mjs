// A translated docs page has translated heading ids, so a link with the English #anchor (the phone app's, a README's, a bookmark)
// landed at the top of the page. Each heading of docs/pt-BR/<slug>.md also answers to the id of the English heading in the same place.
import { readFileSync } from "node:fs";
import { createMarkdownProcessor } from "@astrojs/markdown-remark";
import rehypeSlug from "rehype-slug";
import remarkDocsTitle from "./remark-docs-title.mjs";

const TRANSLATION = /^(.*[/\\]docs[/\\])pt-BR[/\\](.+\.md)$/;
const english = createMarkdownProcessor({ remarkPlugins: [remarkDocsTitle], rehypePlugins: [rehypeSlug], syntaxHighlight: false });
const isHeading = (n) => n.type === "element" && /^h[1-6]$/.test(n.tagName);

const headingsOf = (node, out = []) => {
	if (isHeading(node)) out.push(node);
	else for (const child of node.children ?? []) headingsOf(child, out);
	return out;
};

export default function rehypeEnglishAnchors() {
	return async (tree, file) => {
		const m = TRANSLATION.exec(file.path ?? "");
		if (!m) return;
		const source = readFileSync(m[1] + m[2], "utf8").replace(/^---\n[\s\S]*?\n---\n/, "");
		const originals = (await (await english).render(source)).metadata.headings;
		const headings = headingsOf(tree);
		// Only an identical outline can be paired by position; a translation that is behind keeps its own ids.
		if (originals.length !== headings.length || originals.some((o, i) => `h${o.depth}` !== headings[i].tagName)) return;
		const taken = new Set(headings.map((h) => h.properties.id));
		headings.forEach((h, i) => {
			const id = originals[i].slug;
			if (!taken.has(id)) h.children.unshift({ type: "element", tagName: "span", properties: { id }, children: [] });
		});
	};
}
