// /llms-full.txt: the English docs in one file, in the order of the index (src/lib/llms.ts).
import type { APIRoute } from "astro";
import intro from "../data/llms-intro.md?raw";
import { llmsGroups, loadNav, markdownOf } from "../lib/docs";
import { indexOrder, llmsFull } from "../lib/llms";

export const GET: APIRoute = async () => {
	const { entries } = await loadNav();
	const byId = new Map(entries.map((e) => [e.id, e]));
	const pages = indexOrder(await llmsGroups("en")).map((p) => ({ slug: p.slug, markdown: markdownOf(byId.get(p.slug)!) }));
	return new Response(llmsFull(pages, intro), { headers: { "content-type": "text/plain; charset=utf-8" } });
};
