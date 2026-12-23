// Targets the guard cannot tell. It reads the variables a command line assigns itself (and HOME, PWD, TMPDIR) and three
// substitutions agents rely on (`mktemp`, `pwd`, `git rev-parse --show-toplevel`); anything else stays as written, and a
// destructive command aimed at it is refused.
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import type { Ctx } from "./context";
import { underScratch } from "./checkouts";
import { closeParen, parseShell } from "./shell";
import { deny, type Verdict } from "./verdict";

export interface State {
	cwd: string;
	/** Variables assigned so far in the command line. */
	env: Record<string, string>;
	/** The `cd` target that could not be read: relative paths point nowhere known until an absolute `cd`. */
	lost?: string;
}

/** The value of a `for` or `read` variable: unknown, and one of many. */
export const LOOP = "$(loop)";

const VARIABLE = /^\$(?:\{([A-Za-z_]\w*)(?::?[-?=][^}]*)?\}|([A-Za-z_]\w*))/;

function lookup(ctx: Ctx, state: State, name: string): string | undefined {
	if (Object.hasOwn(state.env, name)) return /[$`]/.test(state.env[name]) ? undefined : state.env[name];
	if (name === "HOME") return ctx.home;
	if (name === "TMPDIR") return tmpdir();
	if (name === "PWD" && state.lost === undefined) return state.cwd;
	return undefined;
}

/** What `$(inner)` prints, for the few commands whose answer is certain enough. */
function substitution(ctx: Ctx, state: State, inner: string): string | undefined {
	const segments = parseShell(inner);
	if (segments.length !== 1) return undefined;
	const [cmd, ...args] = segments[0].words.map((w) => expand(ctx, state, w));
	if (cmd === "pwd") return state.lost === undefined ? state.cwd : undefined;
	if (cmd === "git") {
		const dir = args[0] === "-C" ? args.splice(0, 2)[1] : ".";
		if (args.join(" ") !== "rev-parse --show-toplevel" || /[$`]/.test(dir) || (state.lost !== undefined && !isAbsolute(dir))) return undefined;
		return ctx.treeAt(ctx.physical(dir, state.cwd))?.root;
	}
	if (cmd !== "mktemp") return undefined;
	let parent: string | undefined;
	let template: string | undefined;
	let inTmp = false;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "-p") parent = args[++i];
		else if (a.startsWith("--tmpdir")) parent = a.slice("--tmpdir=".length) || tmpdir();
		else if (a === "-t") inTmp = true;
		else if (!a.startsWith("-")) template = a;
	}
	if (inTmp) parent ??= tmpdir();
	const name = template ?? "mktemp.XXXXXX";
	const path = parent !== undefined ? join(parent, name) : template === undefined ? join(tmpdir(), name) : template;
	if (/[$`]/.test(path) || (state.lost !== undefined && !isAbsolute(path))) return undefined;
	return ctx.physical(path, state.cwd);
}

/** `word` with what can be known put in; the rest stays as written. */
export function expand(ctx: Ctx, state: State, word: string): string {
	if (!word.includes("$")) return word;
	let out = "";
	for (let i = 0; i < word.length; ) {
		if (word.startsWith("$(", i)) {
			const close = closeParen(word, i + 2);
			out += substitution(ctx, state, word.slice(i + 2, close)) ?? word.slice(i, close + 1);
			i = close + 1;
			continue;
		}
		const m = VARIABLE.exec(word.slice(i));
		if (m) {
			out += lookup(ctx, state, m[1] ?? m[2]) ?? m[0];
			i += m[0].length;
		} else out += word[i++];
	}
	return out;
}

/** Can `path` not be told: something unknown in it, or relative to an unknown directory. */
export const unresolved = (state: State, path: string): boolean => /[$`]/.test(path) || (state.lost !== undefined && !isAbsolute(path) && !path.startsWith("~"));

export const refersToLoop = (state: State, word: string): boolean => [...word.matchAll(/\$\{?([A-Za-z_]\w*)/g)].some((m) => state.env[m[1]] === LOOP);

/** `/tmp/x-$i`: whatever the unknown part is, it lands under a temp dir. */
export function underTemp(ctx: Ctx, path: string): boolean {
	const at = path.search(/[$`]/);
	if (at < 0 || path.slice(at).includes("..")) return false;
	const dir = path.slice(0, path.lastIndexOf("/", at) + 1);
	return isAbsolute(dir) && underScratch(ctx, ctx.physical(dir));
}

export function unresolvedVerdict(ctx: Ctx, what: string, target: string): Verdict | undefined {
	return deny(
		ctx,
		"delete",
		`refused: ${what} on \`${target}\`, which the guard cannot resolve (a shell variable, a loop, xargs or a command substitution), so it may be a checkout that is not yours. Write the literal path, or assign it in the same command (D=/absolute/path, or D=$(mktemp -d) for scratch).`,
	);
}
