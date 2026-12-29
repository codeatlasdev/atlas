// Checkouts that are not the session's: who may delete or move them. A checkout is "foreign" unless it is the session's
// own, lives in a scratch dir, or is locked with `owner=session:<this session>` (docs/contributing.md "Agent guards").
import { type Dirent, existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import type { Ctx, Tree } from "./context";
import { checkoutOfGitDir, lockOwner } from "./locks";
import { inside } from "./paths";
import { deny, type Verdict } from "./verdict";

export const underScratch = (ctx: Ctx, p: string): boolean =>
	// ~/.atlas is the agents' own state, but the worktrees in it are somebody's work like any other.
	ctx.scratch.some((d) => inside(d, p)) && !inside(ctx.physical(join(ctx.home, ".atlas", "worktrees"), ctx.cwd), p);

/** The deepest checkout of `all` that contains `p`. */
export function deepest(all: string[], p: string): string | undefined {
	let best: string | undefined;
	for (const w of all) if (inside(w, p) && (best === undefined || w.length > best.length)) best = w;
	return best;
}

/** Locked by this very session (its lock reason is `owner=session:<id>`). */
export function lockedByMe(ctx: Ctx, tree: Tree, root: string): boolean {
	const reason = tree.locks.get(root);
	return reason !== undefined && ctx.session !== undefined && lockOwner(reason) === `session:${ctx.session}`;
}

/** Is the checkout `root` someone else's: not the session's own, not scratch, not locked by this session. */
export function foreign(ctx: Ctx, root: string, tree: Tree): boolean {
	return root !== ctx.tree()?.root && !underScratch(ctx, root) && !lockedByMe(ctx, tree, root);
}

/** The foreign checkout that contains `dir`, if any. */
export function foreignCheckout(ctx: Ctx, dir: string): string | undefined {
	const tree = ctx.treeAt(dir);
	const root = tree && deepest(tree.all, dir);
	return tree && root && foreign(ctx, root, tree) ? root : undefined;
}

/** The checkout whose git directory is `gitDir` (what `--git-dir` / `GIT_DIR` select), or `undefined`. */
export function checkoutOfGitDirectory(ctx: Ctx, gitDir: string): string | undefined {
	let g = gitDir;
	try {
		if (statSync(g).isFile()) {
			const target = /^gitdir:\s*(.+)$/m.exec(readFileSync(g, "utf8"))?.[1]?.trim();
			if (target) g = ctx.physical(target, dirname(g));
		}
	} catch {
		// not there: fall through with the path as given
	}
	const linked = basename(dirname(g)) === "worktrees";
	const common = linked ? dirname(dirname(g)) : g;
	const tree = ctx.treeAt(dirname(common));
	if (!tree) return undefined;
	return linked ? checkoutOfGitDir(g, tree.all, ctx.physical) : tree.main;
}

const SKIP_DIRS: Record<string, true> = { node_modules: true, ".git": true, target: true, ".cache": true, ".venv": true };
const SCAN_DEPTH = 3;
const SCAN_BUDGET = 4000;
const GLOB_LIMIT = 2000;

/** Checkouts below `root` (a directory that is not itself inside one): found by their `.git`, a few levels down. */
function scanBelow(ctx: Ctx, root: string, out: Map<string, Tree>): void {
	const queue: [string, number][] = [[root, 0]];
	for (let seen = 0; queue.length && seen < SCAN_BUDGET; seen++) {
		const [dir, depth] = queue.shift() as [string, number];
		let entries: Dirent[];
		try {
			entries = readdirSync(dir, { withFileTypes: true });
		} catch {
			continue;
		}
		for (const e of entries) {
			if (!e.isDirectory() || Object.hasOwn(SKIP_DIRS, e.name)) continue;
			const d = join(dir, e.name);
			if (existsSync(join(d, ".git"))) {
				const t = ctx.treeAt(d);
				if (t) for (const w of t.all) if (inside(root, w)) out.set(w, t);
			} else if (depth + 1 < SCAN_DEPTH) queue.push([d, depth + 1]);
		}
	}
}

/** Every checkout the path `abs` is, lies in, or contains. */
function hitsAt(ctx: Ctx, abs: string, out: Map<string, Tree>): void {
	const tree = ctx.treeAt(abs);
	const own = tree && deepest(tree.all, abs);
	if (tree && own) out.set(own, tree);
	if (tree) for (const w of tree.all) if (w !== own && inside(abs, w)) out.set(w, tree);
	if (!own) scanBelow(ctx, abs, out);
}

/** The real paths a command word names: itself, or what its glob matches (`atlas-wt-*`). */
function targets(ctx: Ctx, raw: string, base: string): string[] {
	const g = raw.search(/[*?[{]/);
	if (g < 0) return [ctx.physical(raw, base)];
	const cut = raw.lastIndexOf("/", g);
	const dir = ctx.physical(cut < 0 ? "." : raw.slice(0, cut) || "/", base);
	if (typeof Bun === "undefined") return [dir];
	const out: string[] = [];
	try {
		for (const m of new Bun.Glob(raw.slice(cut + 1)).scanSync({ cwd: dir, onlyFiles: false, dot: true, followSymlinks: false })) {
			out.push(ctx.physical(join(dir, m)));
			if (out.length >= GLOB_LIMIT) break;
		}
	} catch {
		return [dir];
	}
	return out;
}

/**
 * Refuse `what` (a command or a piece of code that deletes, moves or makes unusable the path `raw`) when it hits a checkout
 * that is not the session's: the path is inside one, is one, or contains one (`rm -rf ~/Projetos/codeatlasdev/atlas-wt-*`).
 */
export function deleteVerdict(ctx: Ctx, raw: string, base: string, what: string): Verdict | undefined {
	if (!raw || /[$`]/.test(raw) || raw.startsWith("/dev/")) return undefined; // cannot be resolved statically
	const hits = new Map<string, Tree>();
	for (const t of targets(ctx, raw, base)) hitsAt(ctx, t, hits);
	const roots = [...hits].filter(([root, tree]) => foreign(ctx, root, tree)).map(([root]) => root).sort();
	if (!roots.length) return undefined;
	const list = roots.slice(0, 5).join(", ") + (roots.length > 5 ? ` and ${roots.length - 5} more` : "");
	return deny(
		ctx,
		"delete",
		`refused: ${what} ${raw} would delete or move files of ${roots.length === 1 ? "a checkout that is" : `${roots.length} checkouts that are`} not yours: ${list}. A worktree belongs to whoever created it (its lock reason names the owner); nothing in it is yours to remove, and \`rm\` ignores git's locks. Remove only a worktree you created: git worktree unlock <dir> && git worktree remove <dir> (it is locked with your session as owner). Anything else: leave it, or ask the maintainer.`,
	);
}
