// bun scripts/unused.ts [--changed] [--base <ref>]
// Fails on code nothing uses: a TS/Svelte/Astro export or file, a Rust `pub` item, a Cargo dependency (cargo-machete).
// --changed reports only what the tree has and the merge base (scripts/lib/base.ts) did not.
// Names are matched as text, so a name shared by two things hides a dead one; it never reports a live one for that.
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, posix } from "node:path";
import { resolveBase } from "./lib/base.ts";

export type Tree = Map<string, string>;

const WEB_ROOTS = /^(apps\/desktop|scripts|studio|site)\//;
const WEB = /\.(ts|tsx|js|mjs|svelte|astro)$/;
const GENERATED = /(^|\/)(node_modules|paraglide|gen|\.svelte-kit|\.astro|\.i18n|dist|build|public|static)\//;
const TEST = /\.test\.|(^|\/)(test|tests|__tests__|__fixtures__|fixtures)\//;
/** Files a framework or a loader takes by their place: they and their exports are used. */
const BY_PLACE = [
	/\/routes\/(.*\/)?\+[^/]+$/,
	/\/hooks(\.\w+)?\.ts$/,
	/\.d\.ts$/,
	/\.config\.\w+$/,
	/^site\/(src\/pages|functions)\/|^site\/src\/middleware\.ts$/,
	/^scripts\/i18n\/checks\//, // scripts/i18n/check.ts loads every file there
	/^studio\/(recipes|films)\//, // `bun studio run <path>`
];
/** Text that can name a script to run it. */
const MENTIONS = /\.(json|ya?ml|toml|sh|ps1|md|ts|mjs|js|rs|py)$/;

// Whole comment lines only: a `/*` inside a string (a glob) must not swallow the code after it.
const COMMENT_LINE = /^[ \t]*(\/\/|\/\*|\*|<!--).*$/gm;
const IDENT = /[A-Za-z_$][\w$]*/g;

function count(texts: Iterable<string>): Map<string, number> {
	const n = new Map<string, number>();
	for (const t of texts) for (const w of t.match(IDENT) ?? []) n.set(w, (n.get(w) ?? 0) + 1);
	return n;
}

const EXPORT = /^[ \t]*export[ \t]+(?:declare[ \t]+)?(?:abstract[ \t]+)?(?:async[ \t]+)?(?:function\*?|const|let|class|type|interface|enum)[ \t]+([A-Za-z_$][\w$]*)/gm;
const IMPORT = /(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\(\s*|new URL\(\s*|\bmock\.module\(\s*)["'`]([^"'`\n]+)["'`]/g;
const GLOB = /import\.meta\.glob(?:<[\s\S]{0,300}?>)?\(\s*(\[[^\]]*\]|["'`][^"'`]+["'`])/g;

function resolve(tree: Tree, from: string, spec: string): string | undefined {
	const s = spec.split("?")[0]!;
	let p: string;
	if (/^[#$]lib(\/|$)/.test(s)) p = `apps/desktop/src/lib${s.slice(4)}`;
	else if (s.startsWith(".")) p = posix.normalize(posix.join(posix.dirname(from), s));
	else return undefined;
	return [p, `${p}.ts`, `${p}.svelte`, `${p}.svelte.ts`, `${p}.js`, `${p}/index.ts`, p.replace(/\.js$/, ".ts")].find((c) => tree.has(c));
}

/** The TS/Svelte/Astro files and exports of `tree` that nothing uses. */
export function unusedWeb(tree: Tree): string[] {
	const web = [...tree.keys()].filter((f) => WEB.test(f) && WEB_ROOTS.test(f) && !GENERATED.test(f));
	const src = new Map(web.map((f) => [f, tree.get(f)!.replace(COMMENT_LINE, "")]));
	const names = count(src.values());
	const imported = new Set<string>();
	for (const [from, text] of src) {
		for (const m of text.matchAll(IMPORT)) {
			const to = resolve(tree, from, m[1]!);
			if (to && to !== from) imported.add(to);
		}
		// `import.meta.glob` patterns are relative to the file; read them from the raw text, where `/*` is not a comment.
		for (const g of tree.get(from)!.matchAll(GLOB)) {
			for (const [, pattern] of g[1]!.matchAll(/["'`]([^"'`]+)["'`]/g)) {
				const glob = new Bun.Glob(posix.normalize(posix.join(posix.dirname(from), pattern!)));
				for (const f of web) if (glob.match(f)) imported.add(f);
			}
		}
	}
	// A CLI entry is run, not imported: a script with a shebang, or one that another file names.
	const orphans = web.filter((f) => !imported.has(f) && !TEST.test(f) && !BY_PLACE.some((p) => p.test(f)));
	const texts = [...tree].filter(([f]) => MENTIONS.test(f) && f !== "CHANGELOG.md" && !f.startsWith("changes/"));
	const out: string[] = [];
	for (const f of orphans) {
		const script = /(^|\/)(scripts|gallery)\/|^studio\/src\/cli\.ts$/.test(f);
		const base = posix.basename(f);
		if (script && (tree.get(f)!.startsWith("#!") || texts.some(([g, t]) => g !== f && t.includes(base)))) continue;
		out.push(`${f}: nothing imports or runs this file`);
	}
	for (const [f, text] of src) {
		if (TEST.test(f) || BY_PLACE.some((p) => p.test(f))) continue;
		for (const m of text.matchAll(EXPORT)) if (names.get(m[1]!) === 1) out.push(`${f}: export \`${m[1]}\` is used nowhere`);
	}
	return out;
}

const PUB = /^[ \t]*pub(?:\([a-z]+\))?[ \t]+(?:(?:async|unsafe|const)[ \t]+)*(?:fn|struct|enum|const|static|type|trait)[ \t]+([A-Za-z_]\w*)/gm;

/** The `pub` items of the Rust sources whose name appears only where they are defined. */
export function unusedRust(tree: Tree): string[] {
	const src = new Map([...tree].filter(([f]) => f.endsWith(".rs")).map(([f, t]) => [f, t.replace(COMMENT_LINE, "")]));
	const names = count(src.values());
	const out: string[] = [];
	for (const [f, text] of src) {
		if (!/^(crates|apps\/mobile\/native)\//.test(f) || f.endsWith("frb_generated.rs")) continue;
		for (const m of text.matchAll(PUB)) if (names.get(m[1]!) === 1) out.push(`${f}: \`pub\` item \`${m[1]}\` is used nowhere`);
	}
	return out;
}

export const unused = (tree: Tree) => [...unusedWeb(tree), ...unusedRust(tree)];

const wanted = (f: string) => !GENERATED.test(f) && (f.endsWith(".rs") || WEB.test(f) || MENTIONS.test(f));

function git(root: string, args: string[], stdin?: string): Buffer {
	const r = Bun.spawnSync(["git", ...args], { cwd: root, ...(stdin === undefined ? {} : { stdin: Buffer.from(stdin) }) });
	if (r.exitCode !== 0) throw new Error(`git ${args[0]}: ${r.stderr.toString().trim()}`);
	return r.stdout;
}

/** The tracked and not-yet-ignored files of the work tree. */
export function workTree(root: string): Tree {
	const tree: Tree = new Map();
	for (const f of git(root, ["ls-files", "-z", "--cached", "--others", "--exclude-standard"]).toString().split("\0")) {
		const path = join(root, f);
		if (f && wanted(f) && existsSync(path)) tree.set(f, readFileSync(path, "utf8"));
	}
	return tree;
}

/** The same files as they were at `commit`. */
export function commitTree(root: string, commit: string): Tree {
	const paths = git(root, ["ls-tree", "-r", "-z", "--name-only", commit]).toString().split("\0").filter((f) => f && wanted(f));
	const blobs = git(root, ["cat-file", "--batch"], paths.map((f) => `${commit}:${f}\n`).join(""));
	const tree: Tree = new Map();
	let at = 0;
	for (const f of paths) {
		const eol = blobs.indexOf(10, at);
		const size = Number(blobs.subarray(at, eol).toString().split(" ")[2]);
		tree.set(f, blobs.subarray(eol + 1, eol + 1 + size).toString());
		at = eol + 1 + size + 1;
	}
	return tree;
}

/** The tree's findings that the merge base did not have; all of them when there is no base. */
export function introduced(root: string, explicit?: string): string[] {
	const found = unused(workTree(root));
	if (!found.length) return found;
	const base = resolveBase(root, process.env, explicit);
	if (!base) return found;
	const before = new Set(unused(commitTree(root, base.mb)));
	return found.filter((f) => !before.has(f));
}

/** cargo-machete's findings. Absent on a dev machine it is named as skipped; CI installs it. */
function machete(root: string): string[] {
	const installed = Bun.spawnSync(["cargo", "machete", "--version"], { cwd: root }).exitCode === 0;
	if (!installed) {
		if (process.env.GITHUB_ACTIONS === "true") return ["cargo-machete is not installed on this runner"];
		console.log("unused: Cargo dependencies NOT checked (cargo install cargo-machete); CI checks them");
		return [];
	}
	const r = Bun.spawnSync(["cargo", "machete", "crates", "apps/mobile/native"], { cwd: root });
	return r.exitCode === 0 ? [] : [`cargo machete:\n${r.stdout.toString().trim()}`];
}

if (import.meta.main) {
	const root = dirname(import.meta.dir);
	const args = process.argv.slice(2);
	const found = args.includes("--changed") ? introduced(root, args.includes("--base") ? args[args.indexOf("--base") + 1] : undefined) : unused(workTree(root));
	found.push(...machete(root));
	for (const f of found) console.error(f);
	if (found.length) {
		console.error(`unused: ${found.length} finding(s). Delete the code, or make what should use it use it.`);
		process.exit(1);
	}
	console.log("unused: nothing");
}
