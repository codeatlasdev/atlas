// Changelog notes, one file per change: `changes/<slug>.md`. Nobody writes under `## [Unreleased]` of CHANGELOG.md, so two
// branches never edit the same lines; the release joins the notes into the version's section and deletes them.
//
//   ---
//   section: Added            (one of SECTIONS)
//   areas: crew, desktop      (changelog-areas.ts)
//   ---
//   **Title.** The entry, without the `- ` bullet. Further lines (a `Try:` line, `<!-- internal -->`, a nested list)
//   are written unindented here and indented under the bullet when joined.
//
//   bun run change:new --section fixed --areas cli --text "**Title.** body" [--try "…" [--show id] | --internal]
//   bun run change:import       a branch that still edits CHANGELOG.md: its entries become notes
//   bun scripts/changes.ts preview | join <version> [--date YYYY-MM-DD]
//
// Every command takes --json, --dry-run where it writes, and --root <checkout>. Exit 0 done (or nothing to do),
// 1 refused (a bad note, a different note of that name), 2 usage.

import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { AREAS, readAreas } from "./changelog-areas.ts";
import { catalogProblems, newsProblems, parseNews, withTry } from "./crew-news-data.ts";
import { readCatalog } from "./crew-news.ts";

export const SECTIONS = ["Added", "Changed", "Deprecated", "Removed", "Fixed", "Security"] as const;
export type Section = (typeof SECTIONS)[number];
export const NOTES_DIR = "changes";

export interface Note {
	/** Repository-relative, `changes/<slug>.md`. */
	file: string;
	section: Section;
	areas: string[];
	/** The entry's markdown: first line the lead, no bullet, no areas marker, continuation lines unindented. */
	body: string;
}

/** The marker that ends an entry's first line; one quoted earlier in the line is the entry's own text. */
const END_MARKER = /[ \t]*<!--\s*areas:[^>]*-->\s*$/;
const sectionNamed = (name: string) => SECTIONS.find((s) => s.toLowerCase() === name.trim().toLowerCase());
const areaList = (value: string) => value.split(",").map((a) => a.trim()).filter(Boolean);
const unknownAreas = (areas: string[]) => areas.filter((a) => !(AREAS as readonly string[]).includes(a));

export const formatNote = (n: Omit<Note, "file">) => `---\nsection: ${n.section}\nareas: ${n.areas.join(", ")}\n---\n${n.body}\n`;

/** The note of `text`, or why it is not one. */
export function parseNote(file: string, text: string): Note | string {
	const m = /^---\n([\s\S]*?)\n---\n([\s\S]*)$/.exec(text.replace(/\r\n/g, "\n"));
	if (!m) return "no front matter (`---`, section:, areas:, `---`, then the entry); `bun run change:new` writes it";
	const fields = new Map(m[1]!.split("\n").map((l) => [l.slice(0, l.indexOf(":")).trim(), l.slice(l.indexOf(":") + 1).trim()]));
	const section = sectionNamed(fields.get("section") ?? "");
	if (!section) return `section must be one of ${SECTIONS.join(", ")}`;
	const areas = areaList(fields.get("areas") ?? "");
	if (areas.length === 0 || unknownAreas(areas).length) return `areas must be one or more of ${AREAS.join(", ")}${unknownAreas(areas).length ? ` (unknown: ${unknownAreas(areas).join(", ")})` : ""}`;
	const body = m[2]!.replace(/\n+$/, "");
	if (!body.trim()) return "the entry is empty";
	if (/^(\s|- |#)/.test(body)) return "start the entry with its text, without a bullet, heading or indent";
	if (END_MARKER.test(body.split("\n")[0]!)) return "the areas go in the front matter, not in the entry";
	return { file, section, areas, body };
}

/** Every note of the checkout at `root`, in file-name order, and the files that are not notes. */
export function readNotes(root: string): { notes: Note[]; problems: { file: string; message: string }[] } {
	const notes: Note[] = [];
	const problems: { file: string; message: string }[] = [];
	const dir = join(root, NOTES_DIR);
	for (const name of existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".md")).sort() : []) {
		const file = `${NOTES_DIR}/${name}`;
		const n = parseNote(file, readFileSync(join(root, file), "utf8"));
		if (typeof n === "string") problems.push({ file, message: n });
		else notes.push(n);
	}
	return { notes, problems };
}

/** The entry as CHANGELOG.md holds it. */
export function renderEntry(n: Omit<Note, "file">): string {
	const [first, ...rest] = n.body.split("\n");
	return [`- ${first} <!-- areas: ${n.areas.join(", ")} -->`, ...rest.map((l) => (l ? `  ${l}` : ""))].join("\n");
}

const trimBlank = (lines: string[]) => {
	let start = 0;
	let end = lines.length;
	while (start < end && !lines[start]!.trim()) start++;
	while (end > start && !lines[end - 1]!.trim()) end--;
	return lines.slice(start, end);
};

/** `[start, end)` of the `## [name]` section in `lines`, or null. */
function sectionRange(lines: string[], name: string): [number, number] | null {
	const start = lines.findIndex((l) => l.toLowerCase().startsWith(`## [${name.toLowerCase()}]`));
	if (start < 0) return null;
	const end = lines.findIndex((l, i) => i > start && l.startsWith("## "));
	return [start, end < 0 ? lines.length : end];
}

/**
 * CHANGELOG.md with the notes under `## [version]` (created after [Unreleased] with `date` when it is not there):
 * sections in SECTIONS order, entries after the ones already written, in note order. `sources` says which note each
 * line (1-based) of an entry came from. Without notes the text is returned as it is.
 */
export function joinNotes(changelog: string, notes: Note[], version: string, date = ""): { text: string; sources: Map<number, string> } {
	const sources = new Map<number, string>();
	if (notes.length === 0) return { text: changelog, sources };
	const lines = changelog.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n");
	let range = sectionRange(lines, version);
	if (!range) {
		const unreleased = sectionRange(lines, "Unreleased");
		const at = unreleased ? unreleased[1] : lines.findIndex((l) => l.startsWith("## "));
		const where = at < 0 ? lines.length : at;
		lines.splice(where, 0, `## [${version}]${date ? ` - ${date}` : ""}`, "");
		range = [where, where + 2];
	}
	const [start, end] = range;
	const intro: string[] = [];
	const subs: { name: string; body: string[] }[] = [];
	for (const line of lines.slice(start + 1, end)) {
		if (line.startsWith("### ")) subs.push({ name: line.slice(4).trim(), body: [] });
		else (subs.at(-1)?.body ?? intro).push(line);
	}
	const rank = (name: string) => SECTIONS.findIndex((s) => s === name);
	const added = new Map<{ name: string; body: string[] }, Note[]>();
	for (const section of SECTIONS) {
		const mine = notes.filter((n) => n.section === section);
		if (!mine.length) continue;
		let sub = subs.find((s) => s.name === section);
		if (!sub) {
			sub = { name: section, body: [] };
			const next = subs.findIndex((s) => rank(s.name) > rank(section));
			subs.splice(next < 0 ? subs.length : next, 0, sub);
		}
		added.set(sub, mine);
	}
	const out = lines.slice(0, start + 1);
	const block = (body: string[]) => {
		if (body.length) out.push("", ...body);
	};
	block(trimBlank(intro));
	for (const sub of subs) {
		out.push("", `### ${sub.name}`);
		const body = trimBlank(sub.body);
		block(body);
		if (!body.length && added.has(sub)) out.push("");
		for (const n of added.get(sub) ?? []) {
			for (const line of renderEntry(n).split("\n")) {
				out.push(line);
				sources.set(out.length, n.file);
			}
		}
	}
	if (end < lines.length) out.push("");
	out.push(...lines.slice(end));
	return { text: `${out.join("\n")}\n`, sources };
}

/** The top-level entries of `## [Unreleased]`: what a branch from before changes/ wrote. */
export function unreleasedEntries(changelog: string): Omit<Note, "file">[] {
	const lines = changelog.replace(/\r\n/g, "\n").split("\n");
	const range = sectionRange(lines, "Unreleased");
	if (!range) return [];
	const out: Omit<Note, "file">[] = [];
	let section: Section = "Changed";
	let entry: string[] | null = null;
	const close = () => {
		if (!entry) return;
		const [first, ...rest] = trimBlank(entry) as [string, ...string[]];
		out.push({
			section,
			areas: readAreas(END_MARKER.exec(first)?.[0] ?? "")?.areas ?? [],
			body: [first.slice(2).replace(END_MARKER, "").trimEnd(), ...rest.map((l) => l.replace(/^ {2}/, ""))].join("\n"),
		});
		entry = null;
	};
	for (const line of lines.slice(range[0] + 1, range[1])) {
		if (line.startsWith("### ")) {
			close();
			section = sectionNamed(line.slice(4)) ?? "Changed";
		} else if (line.startsWith("- ")) {
			close();
			entry = [line];
		} else if (entry && (line.startsWith(" ") || !line.trim())) entry.push(line);
		else close();
	}
	close();
	return out;
}

const leadOf = (body: string) => {
	const first = body.split("\n")[0]!;
	return /^\*\*(.+?)\*\*/.exec(first)?.[1] ?? /^(.+?)(?:\. |\.$)/.exec(first)?.[1] ?? first;
};

/** A file name from the entry's lead: at most 48 characters, cut at a word. */
export function slugOf(body: string): string {
	let slug = "";
	for (const word of leadOf(body).toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f]/g, "").split(/[^a-z0-9]+/).filter(Boolean)) {
		if (slug && slug.length + 1 + word.length > 48) break;
		slug = slug ? `${slug}-${word}` : word;
	}
	return slug.slice(0, 48) || "change";
}

type Written = { file: string; status: "written" | "updated" | "unchanged" };

function put(root: string, file: string, text: string, dry: boolean): Written["status"] {
	const path = join(root, file);
	const have = existsSync(path) ? readFileSync(path, "utf8").replace(/\r\n/g, "\n") : null;
	if (have === text) return "unchanged";
	if (!dry) {
		mkdirSync(join(root, NOTES_DIR), { recursive: true });
		writeFileSync(path, text);
	}
	return have === null ? "written" : "updated";
}

const git = (root: string, ...args: string[]) => {
	const r = Bun.spawnSync(["git", ...args], { cwd: root, stdout: "pipe", stderr: "pipe" });
	return r.exitCode === 0 ? r.stdout.toString() : null;
};

class Refused extends Error {
	constructor(
		message: string,
		readonly code = 1,
	) {
		super(message);
	}
}

/**
 * Turn what this branch (or a base from before changes/) wrote under [Unreleased] into notes and take the base's CHANGELOG.md. Works before the merge
 * commit (the branch's HEAD is read) and after it.
 */
export function importEntries(root: string, base: string, dry: boolean): { notes: Written[]; warnings: string[] } {
	const theirs = git(root, "show", `${base}:CHANGELOG.md`);
	const fork = git(root, "merge-base", "HEAD", base)?.trim();
	if (theirs === null || !fork) throw new Refused(`no base \`${base}\`: git fetch origin main, or pass --base <ref>`);
	const working = readFileSync(join(root, "CHANGELOG.md"), "utf8");
	// In an unfinished merge HEAD still has the branch's own file, clean of markers and of what a union driver mixed in.
	const merging = git(root, "rev-parse", "--verify", "--quiet", "MERGE_HEAD") !== null;
	const ours = merging ? git(root, "show", "HEAD:CHANGELOG.md")! : working;
	const before = git(root, "show", `${fork}:CHANGELOG.md`) ?? "";

	// What is already written somewhere, as entries: nothing of it is new.
	const known = new Set(unreleasedEntries(before).map(renderEntry));
	const byLead = new Map<string, string>();
	const addNote = (file: string, n: Note | string) => {
		if (typeof n === "string") return;
		known.add(renderEntry(n));
		byLead.set(leadOf(n.body), file);
	};
	for (const file of (git(root, "ls-tree", "--name-only", base, `${NOTES_DIR}/`) ?? "").split("\n").filter((f) => f.endsWith(".md")))
		addNote(file, parseNote(file, git(root, "show", `${base}:${file}`) ?? ""));
	for (const n of readNotes(root).notes) addNote(n.file, n);

	const notes: Written[] = [];
	const warnings: string[] = [];
	const taken = new Set<string>();
	// The base carries entries too while it has not taken changes/ itself.
	for (const e of [...unreleasedEntries(ours), ...unreleasedEntries(theirs)]) {
		if (known.has(renderEntry(e)) || before.includes(renderEntry(e))) continue;
		known.add(renderEntry(e));
		let file = byLead.get(leadOf(e.body));
		if (!file) {
			const slug = slugOf(e.body);
			file = `${NOTES_DIR}/${slug}.md`;
			for (let n = 2; taken.has(file) || existsSync(join(root, file)); n++) file = `${NOTES_DIR}/${slug}-${n}.md`;
		}
		taken.add(file);
		if (!e.areas.length) warnings.push(`${file}: add its areas (${AREAS.join(", ")})`);
		notes.push({ file, status: put(root, file, formatNote(e), dry) });
	}
	const released = (text: string) => text.slice(Math.max(0, text.search(/^## \[\d/m)));
	if (released(ours) !== released(before) && released(ours) !== released(theirs))
		warnings.push(`this branch also edited released sections of CHANGELOG.md; redo that edit: git diff ${fork} HEAD -- CHANGELOG.md`);
	// The base's file; if it still has entries under [Unreleased], this side's empty section goes in their place.
	let result = theirs;
	if (unreleasedEntries(theirs).length) {
		const lines = theirs.split("\n");
		const mine = ours.split("\n");
		const to = sectionRange(lines, "Unreleased")!;
		const from = unreleasedEntries(ours).length ? null : sectionRange(mine, "Unreleased");
		lines.splice(to[0], to[1] - to[0], ...(from ? mine.slice(...from) : ["## [Unreleased]", ""]));
		result = lines.join("\n");
	}
	if (!dry) writeFileSync(join(root, "CHANGELOG.md"), result);
	return { notes, warnings };
}

const USAGE = `usage: bun run change:new --section ${SECTIONS.join("|").toLowerCase()} --areas <a,b> --text "**Title.** body" [--try "…" [--show <id>] | --internal] [--slug <name>] [--replace]
       bun run change:import [--base origin/main]
       bun scripts/changes.ts preview | join <version> [--date YYYY-MM-DD]
       (all: --json --dry-run --root <checkout>; areas: ${AREAS.join(", ")})`;

const VALUE_FLAGS = ["--section", "--areas", "--text", "--try", "--show", "--slug", "--base", "--date", "--root"];
const BOOL_FLAGS = ["--json", "--dry-run", "--internal", "--replace"];

async function main(argv: string[]): Promise<number> {
	const flags = new Map<string, string>();
	const words: string[] = [];
	for (let i = 0; i < argv.length; i++) {
		const a = argv[i]!;
		if (VALUE_FLAGS.includes(a) && i + 1 < argv.length) flags.set(a, argv[++i]!);
		else if (BOOL_FLAGS.includes(a)) flags.set(a, "1");
		else if (a.startsWith("--")) throw new Refused(`unknown or incomplete flag ${a}\n${USAGE}`, 2);
		else words.push(a);
	}
	const root = flags.get("--root") ?? join(import.meta.dir, "..");
	const json = flags.has("--json");
	const dry = flags.has("--dry-run");
	const say = (value: object, human: string) => console.log(json ? JSON.stringify(value) : human);
	const done = (s: Written["status"]) => (dry && s !== "unchanged" ? `would be ${s}` : s);
	const [cmd, arg] = words;

	if (cmd === "new") {
		const usage = (why: string) => new Refused(`${why}\n${USAGE}`, 2);
		const section = sectionNamed(flags.get("--section") ?? "");
		if (!section) throw usage("--section is required");
		const areas = areaList(flags.get("--areas") ?? "");
		if (!areas.length) throw usage("--areas is required");
		if (unknownAreas(areas).length) throw usage(`unknown area ${unknownAreas(areas).join(", ")}`);
		let text = flags.get("--text") ?? "";
		if (text === "-") text = await Bun.stdin.text();
		text = text.trim();
		if (!text) throw usage("--text is required (- reads stdin)");
		if (flags.has("--show") && !flags.has("--try")) throw usage("--show ends a --try line");
		if (flags.has("--try")) text += `\nTry: ${flags.get("--try")!.trim()}${flags.has("--show") ? ` <!-- show: ${flags.get("--show")} -->` : ""}`;
		if (flags.has("--internal")) text += "\n<!-- internal -->";
		const slug = flags.get("--slug") ?? slugOf(text);
		if (!/^[a-z0-9][a-z0-9-]*$/.test(slug)) throw usage("--slug: lower-case letters, digits and dashes");
		const file = `${NOTES_DIR}/${slug}.md`;
		const content = formatNote({ section, areas, body: text });
		const bad = parseNote(file, content);
		if (typeof bad === "string") throw usage(bad);
		const have = existsSync(join(root, file)) ? readFileSync(join(root, file), "utf8").replace(/\r\n/g, "\n") : null;
		if (have !== null && have !== content && !flags.has("--replace")) throw new Refused(`${file} already exists with another text: --replace, or --slug <other name>`);
		const status = put(root, file, content, dry);
		// The Crew's What's new: a headline with a Try line needs its words in the catalog; say the commands now.
		const joined = joinNotes("## [Unreleased]\n", [bad], "Unreleased").text;
		const todo = [...newsProblems(joined, "Unreleased"), ...catalogProblems(withTry(parseNews(joined)), (await readCatalog(root)).en)].map((p) => p.message.replace(/^Unreleased: /, ""));
		say({ file, status, todo }, [`${file}: ${done(status)}`, ...todo.map((t) => `todo: ${t}`)].join("\n"));
	} else if (cmd === "import") {
		const base = flags.get("--base") ?? "origin/main";
		const r = importEntries(root, base, dry);
		say(r, [...r.notes.map((n) => `${n.file}: ${done(n.status)}`), ...r.warnings.map((w) => `warning: ${w}`), r.notes.length ? "next: git add changes CHANGELOG.md, then finish the merge or commit" : "no entry of this branch to import"].join("\n"));
	} else if (cmd === "preview" || (cmd === "join" && arg)) {
		const { notes, problems } = readNotes(root);
		if (problems.length) throw new Refused(problems.map((p) => `${p.file}: ${p.message}`).join("\n"));
		const path = join(root, "CHANGELOG.md");
		const version = cmd === "join" ? arg!.replace(/^v/, "") : "Unreleased";
		const { text } = joinNotes(readFileSync(path, "utf8"), notes, version, cmd === "join" ? (flags.get("--date") ?? new Date().toISOString().slice(0, 10)) : "");
		if (cmd === "preview") {
			const lines = text.split("\n");
			const [start, end] = sectionRange(lines, "Unreleased") ?? [0, 0];
			say({ notes, markdown: lines.slice(start, end).join("\n") }, lines.slice(start, end).join("\n").trimEnd());
		} else {
			if (notes.length && !dry) {
				writeFileSync(path, text);
				for (const n of notes) rmSync(join(root, n.file));
			}
			say({ version, joined: notes.map((n) => n.file) }, notes.length ? `${dry ? "would join" : "joined"} ${notes.length} note(s) into [${version}] of CHANGELOG.md` : "no notes to join");
		}
	} else throw new Refused(USAGE, 2);
	return 0;
}

if (import.meta.main) {
	try {
		process.exit(await main(process.argv.slice(2)));
	} catch (e) {
		if (!(e instanceof Refused)) throw e;
		console.error(e.message);
		process.exit(e.code);
	}
}
