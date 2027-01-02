// /llms.txt: what an agent needs first (src/data/llms-intro.md) and the index of the docs, generated from docs/_nav.json (src/lib/llms.ts).
import type { APIRoute } from "astro";
import intro from "../data/llms-intro.md?raw";
import { llmsGroups } from "../lib/docs";
import { llmsTxt } from "../lib/llms";

export const GET: APIRoute = async () => new Response(llmsTxt(await llmsGroups("en"), "en", intro), { headers: { "content-type": "text/plain; charset=utf-8" } });
