// Changelog notes (`changes/<slug>.md`, see changes.ts) and CHANGELOG.md.
//
//   bun scripts/changelog-lint.ts [path/to/CHANGELOG.md] [--json]
//
// Exit 1: an entry written under [Unreleased] (the release writes CHANGELOG.md; a change has its own file), a note that
// cannot be read, a bad or missing `Try:` line of a Crew headline or its words in the catalog, a command that does not exist, or a `#N` link that points elsewhere. A change to product code with no note is said
// and does not fail: a refactor has nothing to tell.

import { dirname, join } from "node:path";
import { joinNotes, NOTES_DIR, readNotes } from "./changes.ts";
import { readCatalog } from "./crew-news.ts";
import { catalogProblems, newsProblems, parseNews, withTry } from "./crew-news-data.ts";
import { resolveBase } from "./lib/base.ts";
import tree from "../testdata/cli-tree.json";

export type Problem = { line: number; message: string };

export const NO_HAND_EDITS =
	"CHANGELOG.md is written by the release: put the entry in its own file (`bun run change:new --section … --areas … --text …`). A branch that already edited it: `git merge origin/main; bun run change:import`";

/** Links whose label is `#N` while the URL points to another number. */
function linkProblems(text: string): Problem[] {
	return text.split("\n").flatMap((line, i) =>
		[...line.matchAll(/\[#(\d+)\]\(https:\/\/github\.com\/[^)\s]+\/(?:issues|pull)\/(\d+)\)/g)]
			.filter((m) => m[1] !== m[2])
			.map((m) => ({ line: i + 1, message: `link labelled #${m[1]} points to #${m[2]}` })),
	);
}

/** Commands of `atlas work` named without `work`. An older word still runs, and one that is gone may be named to say so. */
export function commandProblems(text: string): Problem[] {
	const top = new Set(tree.map((c) => c.name));
	const work = new Set(tree.find((c) => c.name === "work")!.subcommands.map((c) => c.name));
	return text.split("\n").flatMap((line, i) =>
		[...line.matchAll(/`atlas ([a-z][a-z-]*)/g)]
			.filter(([, word]) => !top.has(word!) && work.has(word!))
			.map(([, word]) => ({ line: i + 1, message: `there is no \`atlas ${word}\`: write \`atlas work ${word}\`` })),
	);
}

/** What is wrong with CHANGELOG.md itself: anything but comments under [Unreleased], and wrong links. */
export function changelogProblems(text: string): Problem[] {
	const problems: Problem[] = [];
	let unreleased = false;
	text.split("\n").forEach((line, i) => {
		if (line.startsWith("## ")) unreleased = /^## \[unreleased\]/i.test(line);
		else if (unreleased && line.trim() && !line.startsWith("<!--")) {
			problems.push({ line: i + 1, message: NO_HAND_EDITS });
			unreleased = false; // said once
		}
	});
	return [...problems, ...linkProblems(text)];
}

/** Code a person runs or reads: the crates, the apps and the shipped skills, without their tests and fixtures. */
const PRODUCT = /^(crates\/[^/]+\/(src|data)\/|apps\/desktop\/src\/|apps\/mobile\/lib\/|skills\/)/;
const NOT_PRODUCT = /(^|\/)(tests?|testdata|__fixtures__|mocks?)(\/|\.rs$)|\.test\.[jt]s$|_test\.dart$|AGENTS\.md$/;

/** What to say when `touched` (the paths a change touches) has product code and no note. */
export function missingNote(touched: string[]): string | null {
	const code = touched.filter((f) => PRODUCT.test(f) && !NOT_PRODUCT.test(f));
	if (!code.length || touched.some((f) => f.startsWith(`${NOTES_DIR}/`) || f === "CHANGELOG.md")) return null;
	return `${code.length} file${code.length === 1 ? "" : "s"} of the product changed (${code.slice(0, 3).join(", ")}) and no note in ${NOTES_DIR}/. If a person notices the change: bun run change:new`;
}

if (import.meta.main) {
	const args = process.argv.slice(2);
	const json = args.includes("--json");
	const path = args.find((a) => !a.startsWith("--")) ?? "CHANGELOG.md";
	const root = dirname(path);
	const text = await Bun.file(path).text();
	const { notes, problems: unreadable } = readNotes(root);
	const joined = joinNotes(text, notes, "Unreleased");
	const found = [
		...changelogProblems(text).map((p) => ({ file: path, ...p })),
		...unreadable.map((p) => ({ file: join(root, p.file), line: 1, message: p.message })),
		// The Try lines under Crew headlines, in the released sections and in the notes. What waits for a release must be
		// complete already, as `bun run release` demands it: 1.5.0-alpha.35 stopped there on eight notes merged long before.
		...[...newsProblems(joined.text, "Unreleased"), ...catalogProblems(withTry(parseNews(joined.text), "Unreleased"), (await readCatalog(root)).en)].map((p) => {
			const note = joined.sources.get(p.line);
			return { file: note ? join(root, note) : path, line: note ? 1 : p.line, message: p.message };
		}),
		...notes.flatMap((n) => [...linkProblems(n.body), ...commandProblems(n.body)].map((p) => ({ file: join(root, n.file), line: p.line + 4, message: p.message }))),
	];
	const base = resolveBase(root);
	const warning = base ? missingNote(base.touched) : null;
	if (json) console.log(JSON.stringify({ problems: found, warnings: warning ? [warning] : [] }));
	else {
		for (const p of found) console.error(`${p.file}:${p.line}: ${p.message}`);
		if (warning) console.error(process.env.GITHUB_ACTIONS === "true" ? `::warning::${warning}` : `warning: ${warning}`);
	}
	process.exit(found.length ? 1 : 0);
}
