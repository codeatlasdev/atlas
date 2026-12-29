// bun run rules [--all] [--base <ref>]: the structural rules (scripts/rules/rules, ast-grep; the two that need a Svelte
// or Dart parser are here) and the length limits
// (scripts/rules/limits.json). Offenders already in the tree are allowed what they are at the merge base
// (scripts/lib/base.ts), never more: there is no baseline file to conflict on or to raise. Only the changed files are
// read, since no other file can have gained anything. --all lists every offender of the tree and fails nothing.
//
//   rule hits      by rule and line text, over the changed files: none may be new (moving old code is fine)
//   file length    not over the limit when new or newly over it; one already over may grow `grow.file` lines per change
//   function       the same, per function name, with `grow.function` (tests are exempt)
//   limits.json    may only go down
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { type DiffBase, resolveBase, showAt } from "../lib/base.ts";
import { fieldHits } from "./fields.ts";
import { tokenize } from "../i18n/hardcoded/dart.ts";
import { agentLists, functions } from "./dart.ts";
import { bareEmptyStates } from "./emptyState.ts";
import { asTypeScript, iconChildren } from "./svelte.ts";

type Lang = "rust" | "ts" | "svelte" | "dart" | "script";
interface Limits {
	file: Record<Lang, number>;
	function: Record<Lang, number>;
	/** Lines a change may add to a file or function that was already over its limit at the merge base. */
	grow: { file: number; function: number };
}
interface Hit {
	rule: string;
	file: string;
	line: number;
	/** The source line: what makes it the same offender after it moved. */
	text: string;
	message: string;
}
interface Span {
	lang: Lang;
	file: string;
	name: string;
	line: number;
	lines: number;
}
interface Measure {
	hits: Hit[];
	functions: Span[];
	files: Map<string, number>;
}

const LIMITS = "scripts/rules/limits.json";
const FN_RULES = ["fn-span-rust", "fn-span-ts", "fn-span-bash"];
const GENERATED = /(^|\/)(node_modules|target|testdata|fixtures|__fixtures__|icon-data)\/|^apps\/mobile\/lib\/src\/rust\/|frb_generated|(agent_registry_data|logo_data)\.dart$|\.g\.dart$|\.d\.ts$|^(site\/public|studio\/assets)\//;
const ICON_CHILD = "an icon passed as a child sits outside the control's icon slot: {#snippet leading()} or {#snippet trailing()} on Button, {#snippet icon()} on DropdownMenuItem and TabsTrigger";
const TEST = /\.test\.ts$|(^|\/)(tests|test|integration_test)\/|(^|\/|_)tests\.rs$/;
const NO_ART = 'an EmptyState without a picture: give it {#snippet art()}<Art scene="…" />{/snippet} (docs/desktop-art.md), or say why not in a comment right above it: <!-- art: none, <why> -->';
const AGENT_DART = "a list of built-in agents was typed again: read builtinAgents (apps/mobile/lib/core/protocol/agent_registry.dart)";

/** The language whose limits `file` is held to; undefined: not hand-written source. */
function langOf(file: string): Lang | undefined {
	if (GENERATED.test(file)) return undefined;
	if (/\.sh$/.test(file) || /^scripts\/.*\.(ts|mjs|js)$/.test(file)) return "script";
	const ext = file.slice(file.lastIndexOf(".") + 1);
	return ({ rs: "rust", ts: "ts", js: "ts", mjs: "ts", svelte: "svelte", dart: "dart" } as Record<string, Lang>)[ext];
}

/** Runs `use` on a scratch tree holding `files` (path to text) and the rules of `root`, so the same path globs apply. */
function inScratch<T>(root: string, files: Map<string, string>, use: (dir: string) => T): T {
	const dir = mkdtempSync(join(tmpdir(), "atlas-rules-"));
	try {
		copyFileSync(join(root, "sgconfig.yml"), join(dir, "sgconfig.yml"));
		cpSync(join(root, "scripts/rules"), join(dir, "scripts/rules"), { recursive: true });
		for (const [file, text] of files) {
			mkdirSync(dirname(join(dir, file)), { recursive: true });
			writeFileSync(join(dir, file), text);
		}
		return use(dir);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

/** ast-grep's findings on `paths` of `dir`: rule hits, and function spans from the fn-span rules. */
function scan(dir: string, paths: string[], astGrep: string, out: Measure) {
	// In slices: a command line has a length limit on Windows.
	for (let i = 0; i < paths.length; i += 200) {
		const argv = [astGrep, "scan", "--json=stream", "--error=unused-suppression", ...FN_RULES.map((r) => `--hint=${r}`), ...paths.slice(i, i + 200)];
		const r = Bun.spawnSync(argv, { cwd: dir, stdout: "pipe", stderr: "pipe" });
		// 0: nothing found, 1: error-level findings. Anything else is ast-grep failing, not the code.
		if (r.exitCode === null || r.exitCode > 1) throw new Error(`ast-grep exited ${r.exitCode}: ${r.stderr.toString()}`);
		for (const line of r.stdout.toString().split("\n")) {
			if (!line) continue;
			const m = JSON.parse(line);
			// A component is scanned as `<name>.svelte.ts` (see ./svelte.ts).
			const scanned: string = m.file.replaceAll("\\", "/");
			const file = scanned.endsWith(".svelte.ts") && !out.files.has(scanned) ? scanned.slice(0, -3) : scanned;
			const at: number = m.range.start.line + 1;
			if (!FN_RULES.includes(m.ruleId)) out.hits.push({ rule: m.ruleId, file, line: at, text: m.lines.trim(), message: m.message });
			else if (!TEST.test(file))
				out.functions.push({ lang: langOf(file)!, file, name: m.metaVariables.single.NAME.text, line: at, lines: m.range.end.line - m.range.start.line + 1 });
		}
	}
}

/** Hits, function spans and line counts of `files` (relative to `dir`, which holds an sgconfig.yml). */
function measure(dir: string, files: string[], astGrep: string): Measure {
	const out: Measure = { hits: [], functions: [], files: new Map() };
	const source: string[] = [];
	const components = new Map<string, string>();
	for (const file of files) {
		const lang = langOf(file);
		if (!lang) continue;
		const text = readFileSync(join(dir, file), "utf8");
		out.files.set(file, text.split("\n").length - (text.endsWith("\n") ? 1 : 0));
		if (lang === "svelte") {
			components.set(`${file}.ts`, asTypeScript(text));
			if (file.startsWith("apps/desktop/src/"))
				for (const line of bareEmptyStates(text))
					out.hits.push({ rule: "empty-state-art", file, line, text: text.split("\n")[line - 1]!.trim(), message: NO_ART });
			for (const line of iconChildren(text)) out.hits.push({ rule: "button-icon-child", file, line, text: text.split("\n")[line - 1]!.trim(), message: ICON_CHILD });
		}
		else if (lang !== "dart") source.push(file);
		else {
			const toks = tokenize(text);
			if (file.startsWith("apps/mobile/lib/"))
				for (const line of agentLists(text, toks))
					out.hits.push({ rule: "agent-id-list-dart", file, line, text: text.split("\n")[line - 1]!.trim(), message: AGENT_DART });
			if (!TEST.test(file)) for (const f of functions(text, toks)) out.functions.push({ lang, file, ...f });
		}
	}
	scan(dir, source, astGrep, out);
	if (components.size > 0) inScratch(dir, components, (scratch) => scan(scratch, [...components.keys()], astGrep, out));
	for (const name of components.keys()) {
		const file = name.slice(0, -3);
		const lines = readFileSync(join(dir, file), "utf8").split("\n");
		for (const h of fieldHits(file, lines.join("\n"))) out.hits.push({ rule: "raw-field", file, ...h, text: lines[h.line - 1]!.trim() });
	}
	return out;
}

/** The changed files as they were at the merge base, written at their path of today into a scratch tree with today's
 * rules, so both sides are judged by the same rules and the same path globs. Deleted files keep their old path. */
function measureBase(root: string, base: DiffBase, astGrep: string): Measure {
	const renamed = new Set([...base.changed].filter(([now, was]) => was !== now).map(([, was]) => was));
	const deleted = base.touched.filter((f) => !base.changed.has(f) && !renamed.has(f));
	const files = new Map<string, string>();
	for (const [now, was] of [...base.changed, ...deleted.map((f) => [f, f] as const)]) {
		const text = was === undefined || !langOf(now) ? undefined : showAt(root, base.mb, was);
		if (text !== undefined) files.set(now, text);
	}
	return inScratch(root, files, (dir) => measure(dir, [...files.keys()], astGrep));
}

const tally = <T>(items: T[], key: (t: T) => string) => Map.groupBy(items, key);

/** Why something `lines` long, `old` lines at the merge base, is too long; undefined when it may stay. New or newly over
 * the limit: never. Already over it: a change may add up to `grow` lines, so a one-line fix needs no refactor. */
function excess(lines: number, old: number | undefined, limit: number, grow: number): string | undefined {
	if (lines <= limit) return undefined;
	if (old === undefined || old <= limit) return `${lines} lines, ${lines - limit} over the limit of ${limit}`;
	if (lines <= old + grow) return undefined;
	return `${lines} lines, ${lines - limit} over the limit of ${limit}; it had ${old} and may grow ${grow} in one change, this one adds ${lines - old}`;
}

/** What `head` has that `base` did not: one message per offender. */
function compare(head: Measure, base: Measure, limits: Limits): string[] {
	const out: string[] = [];
	// By rule and line text over the whole change: old code may move, and fixing one hit does not buy a different one.
	const offender = (h: Hit) => `${h.rule}\0${h.text}`;
	const before = tally(base.hits, offender);
	for (const [key, hits] of tally(head.hits, offender)) {
		for (const h of hits.slice(before.get(key)?.length ?? 0)) out.push(`${h.file}:${h.line}: [${h.rule}] ${h.message}`);
	}
	for (const [file, lines] of head.files) {
		const lang = langOf(file)!;
		const limit = limits.file[lang];
		const old = base.files.get(file);
		const over = excess(lines, old, limit, limits.grow.file);
		if (over) out.push(`${file}: [file-length] ${over}: move code into a module of its own`);
	}
	// By name over the whole change, so a long function may move to another file but not appear or grow. Each is compared
	// with the nearest in length of its own file first: the message names the file that changed.
	const name = (f: Span) => `${f.lang} ${f.name}`;
	const olds = tally(base.functions, name);
	const long = head.functions.filter((f) => f.lines > limits.function[f.lang]).sort((a, b) => b.lines - a.lines);
	for (const [key, spans] of tally(long, name)) {
		const old = [...(olds.get(key) ?? [])].sort((a, b) => b.lines - a.lines);
		const was = new Map<Span, number>();
		for (const f of spans) {
			const own = old.filter((o) => o.file === f.file).sort((a, b) => Math.abs(a.lines - f.lines) - Math.abs(b.lines - f.lines))[0];
			if (own) was.set(f, old.splice(old.indexOf(own), 1)[0]!.lines);
		}
		for (const f of spans) {
			const over = excess(f.lines, was.get(f) ?? old.shift()?.lines, limits.function[f.lang], limits.grow.function);
			if (over) out.push(`${f.file}:${f.line}: [function-length] ${f.name}: ${over}: split it`);
		}
	}
	return out.sort();
}

function raisedLimits(root: string, base: DiffBase, now: Limits): string[] {
	const text = showAt(root, base.mb, LIMITS);
	if (text === undefined) return [];
	const was = JSON.parse(text) as Limits;
	return (["file", "function", "grow"] as const).flatMap((kind) =>
		Object.entries(was[kind] ?? {}).flatMap(([key, n]) => {
			const is = (now[kind] as Record<string, number> | undefined)?.[key];
			return is !== undefined && is <= n ? [] : [`${LIMITS}: [limit-raised] ${kind}.${key} was ${n}, is ${is}: a limit only goes down`];
		}),
	);
}

if (import.meta.main) {
	const args = process.argv.slice(2);
	const value = (flag: string) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
	const root = resolve(value("--root") ?? join(import.meta.dir, "../.."));
	const astGrep = Bun.which("ast-grep", { PATH: join(import.meta.dir, "../../node_modules/.bin") });
	if (!astGrep) {
		console.error("✗ ast-grep is not installed: bun install --frozen-lockfile");
		process.exit(2);
	}
	const limits = JSON.parse(readFileSync(join(root, LIMITS), "utf8")) as Limits;
	const started = performance.now();
	if (args.includes("--all")) {
		const ls = Bun.spawnSync(["git", "ls-files", "-z", "-co", "--exclude-standard"], { cwd: root }).stdout.toString();
		const tree = measure(root, ls.split("\0").filter((f) => f && existsSync(join(root, f))), astGrep);
		const none: Measure = { hits: [], functions: [], files: new Map() };
		console.log(compare(tree, none, limits).join("\n"));
		process.exit(0);
	}
	// A CI run with no base of its own (workflow_dispatch) compares with main, as a dev machine does.
	const base = resolveBase(root, process.env, value("--base")) ?? resolveBase(root, {});
	if (!base) {
		console.error("✗ no merge base to compare with: git fetch origin main, or --base <ref>");
		process.exit(2);
	}
	const head = measure(root, [...base.changed.keys()].filter((f) => existsSync(join(root, f))), astGrep);
	const found = [...raisedLimits(root, base, limits), ...compare(head, measureBase(root, base, astGrep), limits)];
	const took = `${base.changed.size} changed file(s) since ${base.ref}, ${((performance.now() - started) / 1000).toFixed(1)} s`;
	if (found.length === 0) console.log(`✓ rules: ${took}`);
	else {
		console.error(`${found.join("\n")}\n✗ rules: ${found.length} problem(s), ${took}`);
		process.exit(1);
	}
}
