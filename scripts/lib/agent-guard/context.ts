// What the guard needs to know about the machine: which git checkout the session is in, which other checkouts of the
// same repository exist, which of them are locked and by whom, and the maintainer's override. `decide.ts` only talks to
// this interface, so its rules are table-tested with plain objects; `realCtx` fills it from git and the environment.
import { spawnSync } from "node:child_process";
import { statSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { parseWorktreeList } from "./locks";
import { physical } from "./paths";

/** What `ATLAS_MAINTAINER_OK` can lift (comma list, or `all`). */
export const ACTIONS = ["write", "push", "force-push", "merge", "stash", "delete", "config", "heavy"] as const;
export type Action = (typeof ACTIONS)[number];

export interface Tree {
	/** Top level of the checkout the session runs in. */
	root: string;
	/** The session runs in the repository's primary checkout (the one that owns `.git/`), not a linked worktree. */
	primary: boolean;
	/** Top levels of every checkout of this repository, the primary one and the session's own included. */
	all: string[];
	/** The primary checkout (the first entry of `git worktree list`). */
	main: string;
	/** `git config atlas.agentWrites deny`: the maintainer asked to keep agents out of the primary checkout. */
	denyPrimary: boolean;
	/** Top level of each locked worktree to its lock reason (`""`: locked without one), as `git worktree list` reports it. */
	locks: ReadonlyMap<string, string>;
}

export interface Ctx {
	/** Where the session started. */
	cwd: string;
	home: string;
	/** Directories agents may always write: temp dirs and the harnesses' own state. */
	scratch: string[];
	/** `ATLAS_MAINTAINER_OK` actions the maintainer put in this process's environment. */
	override: ReadonlySet<string>;
	/** The agent session this process serves (omp `getSessionId()`, hook payload `session_id`), when the harness says. */
	session?: string;
	/** The session runs inside a job that holds a heavy slot (`ATLAS_HEAVY_JOB`): nothing more to queue. */
	heavyJob: boolean;
	/** The checkout the session runs in. `undefined` outside git: "outside mode", only the rules about checkouts apply. */
	tree(): Tree | undefined;
	/** The checkout containing `dir` (which may not exist yet), of any repository; `undefined` outside git. */
	treeAt(dir: string): Tree | undefined;
	/** Real location of `p` (relative to `base`, default the session cwd). */
	physical(p: string, base?: string): string;
	/** Branch checked out in the checkout containing `dir`. */
	branch(dir: string): string | undefined;
}

/** The environment variable a maintainer sets, before launching the agent, to lift a guard. Agents never set it. */
export const OVERRIDE_ENV = "ATLAS_MAINTAINER_OK";

/** The same actions granted to every session on this machine: `git config --global atlas.maintainerOk merge,push`. Only
 * the global config counts (a repository's own config travels with worktrees agents write), and agents cannot set it. */
export const GRANT_KEY = "atlas.maintainerOk";

function git(cwd: string, args: string[]): { code: number; out: string } {
	const r = spawnSync("git", args, {
		cwd,
		encoding: "utf8",
		env: { ...process.env, GIT_OPTIONAL_LOCKS: "0", LC_ALL: "C" },
	});
	return { code: r.status ?? 1, out: (r.stdout ?? "").trim() };
}

function readTree(cwd: string, home: string): Tree | undefined {
	const rp = git(cwd, ["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir", "--absolute-git-dir"]);
	if (rp.code !== 0) return undefined;
	const [top, common, gitDir] = rp.out.split("\n");
	if (!top || !common || !gitDir) return undefined;
	const root = physical(top, cwd, home);
	// `-z` keeps a path with a newline in one piece; git before 2.36 has no `-z` for this command.
	const z = git(cwd, ["worktree", "list", "--porcelain", "-z"]);
	const entries = z.code === 0 ? parseWorktreeList(z.out, true) : parseWorktreeList(git(cwd, ["worktree", "list", "--porcelain"]).out, false);
	const all = entries.map((e) => physical(e.path, cwd, home));
	const locks = new Map(entries.filter((e) => e.lock !== undefined).map((e) => [physical(e.path, cwd, home), e.lock as string]));
	if (!all.includes(root)) all.push(root);
	return {
		root,
		primary: physical(common, cwd, home) === physical(gitDir, cwd, home),
		all,
		main: all[0] ?? root,
		denyPrimary: git(cwd, ["config", "--get", "atlas.agentWrites"]).out === "deny",
		locks,
	};
}

/** The nearest directory at or above `p` that exists: a path about to be created has no checkout of its own yet. */
function existingDir(p: string): string {
	for (let cur = p; ; cur = dirname(cur)) {
		try {
			if (statSync(cur).isDirectory()) return cur;
		} catch {
			// keep climbing
		}
		if (dirname(cur) === cur) return cur;
	}
}

/** `ATLAS_MAINTAINER_OK=push,merge` or `all`: the names that are actions, and the ones that are not (they lift nothing). */
export function parseOverride(raw: string | undefined): { actions: Set<string>; unknown: string[] } {
	const names = (raw ?? "").split(/[\s,]+/).filter(Boolean);
	const known = (n: string) => n === "all" || (ACTIONS as readonly string[]).includes(n);
	return { actions: new Set(names.filter(known)), unknown: names.filter((n) => !known(n)) };
}

const warned = new Set<string>();

export function realCtx(cwd: string, env: Record<string, string | undefined> = process.env, session?: string): Ctx {
	const home = env.HOME ?? env.USERPROFILE ?? homedir();
	const scratch = [tmpdir(), "/tmp", "/var/tmp", ...[".claude", ".codex", ".omp", ".atlas", ".agents"].map((d) => join(home, d))].map(
		(d) => physical(d, cwd, home),
	);
	// The machine's grant is read on every call, so a maintainer gives or takes it back without relaunching a session.
	const granted = spawnSync("git", ["config", "--global", "--get", GRANT_KEY], { encoding: "utf8", env: { ...process.env, ...env } });
	const actions = new Set<string>();
	for (const [source, raw] of [
		[OVERRIDE_ENV, env[OVERRIDE_ENV]],
		[GRANT_KEY, granted.status === 0 ? granted.stdout : ""],
	] as const) {
		const parsed = parseOverride(raw);
		for (const a of parsed.actions) actions.add(a);
		for (const name of parsed.unknown) {
			if (warned.has(name)) continue;
			warned.add(name);
			console.error(`${source}: unknown action '${name}' ignored; valid: ${[...ACTIONS, "all"].join(", ")}`);
		}
	}
	const trees = new Map<string, Tree | undefined>();
	const treeAt = (dir: string): Tree | undefined => {
		const at = existingDir(physical(dir, cwd, home));
		if (!trees.has(at)) trees.set(at, readTree(at, home));
		return trees.get(at);
	};
	return {
		cwd: physical(cwd, cwd, home),
		home,
		scratch,
		override: actions,
		session: session || undefined,
		heavyJob: !!env.ATLAS_HEAVY_JOB,
		tree: () => treeAt(cwd),
		treeAt,
		physical: (p, base) => physical(p, base ?? cwd, home),
		branch: (dir) => git(dir, ["symbolic-ref", "--short", "-q", "HEAD"]).out || undefined,
	};
}

/** Is `ancestor` reachable from `descendant`? An object this clone does not have counts as "no". */
export function isAncestor(cwd: string, ancestor: string, descendant: string): boolean {
	return git(cwd, ["merge-base", "--is-ancestor", ancestor, descendant]).code === 0;
}
