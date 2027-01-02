// /llms.txt, /pt-br/llms.txt and /llms-full.txt (https://llmstxt.org): an index of the docs for models and agents, generated from
// docs/_nav.json and the pages, so it can never list a page that is gone. English prose by policy (llms.txt is machine-facing and not
// translated); the Portuguese index lists the pages that have a real translation, with their Portuguese titles. Pure.
import { SITE } from "../data/site";
import { docPath, localizePath, type Locale } from "./i18n";

export interface LlmsDoc {
	slug: string;
	title: string;
	description?: string;
}
export interface LlmsGroup {
	title: string;
	items: LlmsDoc[];
}

const url = (path: string) => new URL(path, SITE.url).href;
/** `/docs/<slug>.md` in a language: the raw markdown of a docs page (src/pages/docs/[slug].md.ts). */
export const markdownPath = (slug: string, locale: Locale): string => localizePath(`/docs/${slug}.md`, locale);

/** The one sentence about Atlas: the quoted first line of src/data/llms-intro.md. */
const summaryOf = (intro: string) => intro.slice(0, intro.indexOf("\n"));

/** Opened first by people and agents: on top, whatever group they live in. */
const MOST_ASKED = ["atlas-yaml", "local-urls", "worktree-environments", "parallel-agents", "agents", "mcp", "installation", "troubleshooting"];
/** Of the group for people who work on Atlas itself (the one with the contributing guide), the pages others need too. */
const PROJECT = ["product", "versioning", "contributing"];

const entry = (d: LlmsDoc, locale: Locale) => `- [${d.title}](${url(markdownPath(d.slug, locale))})${d.description ? `: ${d.description}` : ""}`;

/** The groups as the index lists them: the most asked first, then the rest in the order of the sidebar. */
function ordered(groups: LlmsGroup[]): LlmsGroup[] {
	const all = new Map(groups.flatMap((g) => g.items).map((d) => [d.slug, d]));
	const rest = groups.map((g) => {
		const project = g.items.some((d) => d.slug === "contributing");
		return { title: g.title, items: g.items.filter((d) => !MOST_ASKED.includes(d.slug) && (!project || PROJECT.includes(d.slug))) };
	});
	return [{ title: "Most asked", items: MOST_ASKED.flatMap((s) => all.get(s) ?? []) }, ...rest].filter((g) => g.items.length);
}

/** The pages of the index, in its order. */
export const indexOrder = (groups: LlmsGroup[]): LlmsDoc[] => ordered(groups).flatMap((g) => g.items);

/** The index of the docs. `groups` are the nav groups in order, with the titles in the language of `locale`; `intro` is what an agent
 * needs first. Why it has this shape and size: docs/site.md, "For agents". */
export function llmsTxt(groups: LlmsGroup[], locale: Locale, intro: string): string {
	const first = locale === "en" ? intro.trim() : `${summaryOf(intro)}\n\nThe Brazilian Portuguese (pt-BR) docs, as markdown. What an agent needs first, and the pages with no translation: ${url("/llms.txt")}.`;
	const sections = ordered(groups).map((g) => `## ${g.title}\n\n${g.items.map((d) => entry(d, locale)).join("\n")}`);
	const more = [`- [What's new](${url(localizePath("/changelog/", locale))}): what changed in each version.`];
	if (locale === "en") more.push(`- [Portuguese (Brazil) docs](${url("/pt-br/llms.txt")})`, `- [These docs in one file](${url("/llms-full.txt")}): over 1 MB. Search in it; do not load it whole.`);
	return `# Atlas\n\n${first}\n\n${sections.join("\n\n")}\n\n## More\n\n${more.join("\n")}\n`;
}

/** The English docs in one file, each page after a comment with its address, in the order of the index: a reader that stops early has
 * read what is asked most. `pages` carry the markdown of docsMarkdown(). */
export function llmsFull(pages: { slug: string; markdown: string }[], intro: string): string {
	const parts = pages.map((p) => `<!-- ${url(docPath(p.slug, "en"))} -->\n\n${p.markdown.trim()}`);
	return `# Atlas documentation\n\n${summaryOf(intro)}\n\nThe English documentation of ${SITE.url} in one file. The index, with what an agent needs first: ${url("/llms.txt")}. Each page starts with a comment naming its address.\n\n${parts.join("\n\n---\n\n")}\n`;
}
