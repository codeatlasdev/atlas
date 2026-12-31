/**
 * Owns: what `/` and `@` offer in the message box: the word being written, the rows that answer it and their order. The
 * engine says its commands, skills and prompts (`chat_commands`), Atlas adds its own, and the place says what else than
 * files there is to point at; nothing here knows an engine.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { fuzzy } from "#lib/fuzzy.ts";
import { indexFor } from "#lib/quickOpen.ts";

/** One thing the engine starts with `/`. */
export interface Command {
	name: string;
	description?: string;
	kind?: "command" | "skill" | "prompt";
	/** Its arguments as the engine writes them; `<…>` is one it needs. */
	hint?: string;
	aliases?: string[];
	/** First arguments with a meaning of their own. */
	subs?: { name: string; description?: string; hint?: string }[];
	/** `yours`, `project`, or the plugin or server it came with. */
	from?: string;
	/** Works in the middle of a message too. */
	midway?: boolean;
}

/** A command of Atlas: the same word in every engine, and it wins over the engine's of that name. */
export interface Own {
	name: string;
	aliases?: string[];
	description: string;
	/** It takes words after its name, and this is what they are. */
	hint?: string | undefined;
	/** What Enter does with it, said under the box. */
	says?: string | undefined;
	/** Undefined: it cannot be done now, for the reason in `off`. */
	run?: ((words: string) => void) | undefined;
	off?: string | undefined;
}

/** Atlas's own command that `text` is, whole, and the words given to it. */
export function ownIn(text: string, own: readonly Own[]): { own: Own; words: string } | undefined {
	const [, name, words = ""] = /^\s*\/(\S+)(?:\s+([\s\S]*))?$/.exec(text) ?? [];
	const mine = name && own.find((o) => o.name === name || o.aliases?.includes(name));
	if (!mine || (words.trim() && !mine.hint)) return;
	return { own: mine, words: words.trim() };
}

/** Something that `@` points at and is no file. hostd tells the engine what the mark means. */
export interface Point {
	section: "change" | "session" | "service" | "server";
	/** As it is listed. */
	label: string;
	detail?: string | undefined;
	/** The mark, as it is written: `@changes`. */
	mark: string;
	/** Whose it is, for its logo: the agent of a session. */
	agent?: string | undefined;
	/** What is in it: the changed files. */
	subs?: Command["subs"];
	/** It cannot be used now, and what to do about it. */
	off?: string | undefined;
}

export type Section = "recent" | "atlas" | "command" | "skill" | "prompt" | "sub" | "file" | Point["section"];

export interface Row {
	id: string;
	section: Section;
	/** As it is written: `/compact`, `src/cart.ts`. */
	label: string;
	detail?: string | undefined;
	hint?: string | undefined;
	from?: string | undefined;
	aliases?: string[] | undefined;
	subs?: Command["subs"];
	/** What takes the place of the word. */
	put?: string;
	run?: (() => void) | undefined;
	off?: string | undefined;
	agent?: string | undefined;
}

/** The word the cursor is in, when it asks for a list. */
export interface Word {
	mark: "/" | "@";
	query: string;
	from: number;
	to: number;
	/** Nothing is before it. */
	opens: boolean;
	/** The command whose first argument it is. */
	of?: string;
}

export function wordAt(text: string, cursor: number): Word | undefined {
	const before = text.slice(0, cursor);
	const to = cursor + (/^\S*/.exec(text.slice(cursor))?.[0].length ?? 0);
	const sub = /^\s*\/(\S+) (\S*)$/.exec(before);
	if (sub) return { mark: "/", query: sub[2]!, from: cursor - sub[2]!.length, to, opens: true, of: sub[1]! };
	const [, mark, query] = /(?:^|\s)([/@])(\S*)$/.exec(before) ?? [];
	// `/etc/hosts` is a path and no command.
	if (!mark || (mark === "/" && query!.includes("/"))) return;
	const from = cursor - query!.length - 1;
	return { mark: mark as "/", query: query!, from, to, opens: !text.slice(0, from).trim() };
}

const FILES = 60;
const RECENT = 4;
const has = (names: readonly string[], q: string, how: (n: string) => boolean) => names.some(how);

/** How well a row answers `q`, higher first; 0: not at all. */
export function rate(row: Pick<Row, "label" | "aliases" | "detail">, q: string): number {
	const query = q.toLowerCase();
	const name = row.label.replace(/^[/@]/, "").toLowerCase();
	const names = [name, ...(row.aliases ?? []).map((a) => a.toLowerCase())];
	if (has(names, query, (n) => n === query)) return 6000;
	if (name.startsWith(query)) return 5000 - name.length;
	if (has(names, query, (n) => n.startsWith(query))) return 4000;
	if (name.split(/[-_:.\s]/).some((w) => w.startsWith(query))) return 3000 - name.length;
	if (name.includes(query)) return 2000 - name.length;
	const letters = fuzzy(query, name);
	// Letters scattered over a long name are no answer.
	if (letters && query.length > 1 && letters - 1000 > query.length * 4) return letters;
	const said = (row.detail ?? "").toLowerCase();
	return query.length > 2 && said.split(/[^\p{L}\p{N}]+/u).some((w) => w.startsWith(query)) ? 1 : 0;
}

export interface Offer {
	commands: readonly Command[];
	own: readonly Own[];
	files: readonly string[];
	points?: readonly Point[];
	/** The names used lately, newest first. */
	used: readonly string[];
}

const ofEngine = (c: Command): Row => ({
	id: `${c.kind ?? "command"}:${c.name}`,
	section: c.kind ?? "command",
	label: `/${c.name}`,
	detail: c.description,
	hint: c.hint,
	from: c.from,
	aliases: c.aliases,
	subs: c.subs,
	put: `/${c.name} `,
});

/** Every command that can stand where `word` is: Atlas's own first, each name once. */
function commandsAt(word: Word, { commands, own }: Offer): Row[] {
	if (!word.opens) return commands.filter((c) => c.midway).map(ofEngine);
	const mine = new Set(own.flatMap((o) => [o.name, ...(o.aliases ?? [])]));
	return [
		...own.map((o): Row => ({
			id: `atlas:${o.name}`,
			section: "atlas",
			label: `/${o.name}`,
			detail: o.description,
			aliases: o.aliases,
			hint: o.hint,
			off: o.off,
			// One that takes words is written, for them to follow.
			...(o.hint ? { put: `/${o.name} ` } : { run: o.run && (() => o.run!("")) }),
		})),
		...commands.filter((c) => !mine.has(c.name)).map(ofEngine),
	];
}

function subsOf(word: Word, commands: readonly Command[]): Row[] {
	const of = commands.find((c) => c.name === word.of || c.aliases?.includes(word.of!));
	const subs = (of?.subs ?? []).map((s): Row => ({
		id: `sub:${s.name}`,
		section: "sub",
		label: s.name,
		detail: s.description,
		hint: s.hint,
		put: `${s.name} `,
	}));
	const q = word.query.toLowerCase();
	return subs.filter((s) => s.label.toLowerCase().startsWith(q) && s.label !== word.query);
}

function filesAt(word: Word, files: readonly string[]): Row[] {
	const paths = indexFor(files)
		.top(word.query, FILES)
		.map((i) => files[i]!);
	return dedupeBy(paths, (path) => path).map((path): Row => ({
		id: `file:${path}`,
		section: "file",
		label: path,
		put: `@${path} `,
	}));
}

const ofPoint = (p: Point): Row => ({
	id: p.mark,
	section: p.section,
	label: p.label,
	detail: p.detail,
	subs: p.subs,
	agent: p.agent,
	off: p.off,
	// `@session:` and `@mcp:` typed by hand find theirs too.
	aliases: [p.mark.slice(1)],
	put: `${p.mark} `,
});

/** With nothing typed a few files, so that what else there is stays in sight; then what a name answers best. */
const FIRST_FILES = 8;
function pointedAt(word: Word, { files, points = [] }: Offer): Row[] {
	const rows = dedupeBy(points, (p) => p.mark).map(ofPoint);
	const found = filesAt(word, files);
	if (!word.query) {
		const [changes, others] = [
			rows.filter((r) => r.section === "change"),
			rows.filter((r) => r.section !== "change"),
		];
		return [...changes, ...(points.length ? found.slice(0, FIRST_FILES) : found), ...others];
	}
	const rated = rows
		.map((row, i) => ({ row, i, rate: rate(row, word.query) }))
		.filter((x) => x.rate)
		.sort((a, b) => b.rate - a.rate || a.i - b.i);
	const strong = rated.filter((x) => x.rate >= 2000).map((x) => x.row);
	return [...strong, ...found, ...rated.filter((x) => x.rate < 2000).map((x) => x.row)];
}

/** Whether `@name` marks one of `points`, or a conversation that is listed no more: hostd finds that one by its id. */
export const isPoint = (name: string, points: readonly Point[]) =>
	points.some((p) => p.mark === `@${name}`) || (points.length > 0 && /^session:\S*[a-z0-9]{8}$/i.test(name));

/** The rows for `word`, best first; with nothing typed after the mark, all of them, section by section. */
export function rowsFor(word: Word, offer: Offer): Row[] {
	if (word.mark === "@") return pointedAt(word, offer);
	if (word.of !== undefined) return subsOf(word, offer.commands);
	const all = commandsAt(word, offer);
	if (word.query)
		return all
			.map((row, i) => ({ row, i, rate: rate(row, word.query) }))
			.filter((x) => x.rate)
			.sort((a, b) => b.rate - a.rate || a.i - b.i)
			.map((x) => x.row);
	const recent = offer.used
		.map((name) => all.find((r) => r.label === `/${name}` && r.section !== "atlas"))
		.filter((r) => r !== undefined)
		.slice(0, RECENT);
	const order: Section[] = ["atlas", "command", "skill", "prompt"];
	return [
		...recent.map((r): Row => ({ ...r, id: `recent:${r.id}`, section: "recent" })),
		...order.flatMap((s) => all.filter((r) => r.section === s)),
	];
}

/** Rows of one section together, in the order they come. A search is one list. */
export function grouped(rows: readonly Row[], searched: boolean): { section?: Section; rows: Row[] }[] {
	if (searched) return rows.length ? [{ rows: [...rows] }] : [];
	const groups: { section: Section; rows: Row[] }[] = [];
	for (const row of rows) {
		const last = groups.at(-1);
		if (last?.section === row.section) last.rows.push(row);
		else groups.push({ section: row.section, rows: [row] });
	}
	return groups;
}

/** `text` with what the row writes in the place of the word, and where the cursor goes. */
export function written(text: string, word: Word, put: string): { text: string; cursor: number } {
	const after = text.slice(word.to);
	const own = after.startsWith(" ") ? put.trimEnd() : put;
	const cursor = word.from + own.length + (own === put ? 0 : 1);
	return { text: text.slice(0, word.from) + own + after, cursor };
}

export interface Run {
	text: string;
	/** A command, a skill or a file the engine will take as one. */
	token?: boolean;
}

/**
 * The draft cut into what is only words and what means something: painted behind the box. `hint`: what the command at the
 * start waits for, while nothing is written after it.
 */
export function painted(
	text: string,
	commands: readonly Command[],
	own: readonly Own[],
	isFile: (path: string) => boolean,
): { runs: Run[]; hint?: string | undefined } {
	const runs: Run[] = [];
	const add = (text: string, token?: boolean) => text && runs.push(token ? { text, token } : { text });
	let done = 0;
	let first: Pick<Command, "hint"> | Own | undefined;
	for (const hit of text.matchAll(/(?<=^|\s)([/@])(\S+)/g)) {
		const opens = !text.slice(0, hit.index).trim();
		const name = hit[2]!.replace(/[.,;!?)]+$/, "");
		let known = hit[1] === "@" ? isFile(name) : false;
		if (hit[1] === "/") {
			const c =
				(opens && own.find((o) => o.name === name || o.aliases?.includes(name))) ||
				commands.find((c) => (opens || c.midway) && (c.name === name || c.aliases?.includes(name)));
			known = !!c;
			if (opens) first = c;
		}
		if (!known) continue;
		add(text.slice(done, hit.index));
		add(hit[1]! + name, true);
		done = hit.index + 1 + name.length;
	}
	add(text.slice(done));
	return { runs, hint: first?.hint && /^\s*\/\S+ $/.test(text) ? first.hint : undefined };
}

const USED = "atlas.chat.used";
const KEPT = 12;

/** The commands a person took, of every engine: newest first, on this computer. */
export function usedNames(): string[] {
	try {
		const kept = JSON.parse(localStorage.getItem(USED) ?? "[]") as unknown;
		return Array.isArray(kept) ? kept.filter((n) => typeof n === "string") : [];
	} catch {
		return [];
	}
}

export function keepUsed(name: string): string[] {
	const next = [name, ...usedNames().filter((n) => n !== name)].slice(0, KEPT);
	localStorage.setItem(USED, JSON.stringify(next));
	return next;
}
