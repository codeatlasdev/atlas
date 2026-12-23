// `git worktree …`: who may create, remove, move and unlock a worktree. Locks are git's own (`locked <reason>` in
// `git worktree list --porcelain`); the reason grammar is in locks.ts. `prune`, `lock`, `list` and `repair` are not
// decided: prune deletes no files and skips locked entries, the others change no checkout.
import { sep } from "node:path";
import type { Ctx, Tree } from "./context";
import { lockedByMe, underScratch } from "./checkouts";
import { lockOwner, sessionReason } from "./locks";
import { deny, type Verdict } from "./verdict";

const unresolvable = (p: string) => /[$`*?[{]/.test(p);

const quote = (w: string) => (/^[\w@%+=:,./~-]+$/.test(w) ? w : `'${w.replaceAll("'", "'\\''")}'`);

/** The worktree of `tree` that `arg` names: its path, or the last path components when they are unique (git's rule). */
function findWorktree(ctx: Ctx, tree: Tree, arg: string, dir: string): string | undefined {
	const abs = ctx.physical(arg, dir);
	if (tree.all.includes(abs)) return abs;
	const tail = sep + arg.replace(/[\\/]+$/, "").split(/[\\/]+/).join(sep);
	const matches = tree.all.filter((w) => w.endsWith(tail));
	return matches.length === 1 ? matches[0] : undefined;
}

function addVerdict(ctx: Ctx, rest: string[], dir: string): Verdict | undefined {
	const positional: string[] = [];
	const kept: string[] = [];
	let lock = false;
	let reason: string | undefined;
	for (let i = 0; i < rest.length; i++) {
		const a = rest[i];
		if (a === "--lock") lock = true;
		else if (a === "--reason") reason = rest[++i] ?? "";
		else if (a.startsWith("--reason=")) reason = a.slice("--reason=".length);
		else {
			kept.push(a);
			if (a === "-b" || a === "-B") kept.push(rest[++i] ?? "");
			else if (!a.startsWith("-")) positional.push(a);
		}
	}
	const target = positional[0];
	if (target === undefined) return undefined;
	if (!unresolvable(target) && underScratch(ctx, ctx.physical(target, dir))) return undefined;
	const owner = lock && reason !== undefined ? lockOwner(reason) : undefined;
	const mine = ctx.session ? owner === `session:${ctx.session}` : owner?.startsWith("session:") === true;
	if (mine) return undefined;
	const fix = `git worktree add --lock --reason "${sessionReason(ctx.session ?? "<your-session-id>", "<short-name>")}" ${kept.map(quote).join(" ")}`;
	const why = !lock || reason === undefined ? "has no `--lock --reason`" : owner === undefined ? "has a lock reason that names no owner" : "locks it for another session";
	return deny(
		ctx,
		"write",
		`refused: this \`git worktree add\` ${why}. A worktree is locked as it is created, with its owner in the reason, so a cleanup (git worktree remove --force, prune) cannot take it from the session that uses it: ${fix}`,
	);
}

/** `args`: what follows `git worktree`; `dir`: where git runs (after `-C`, `GIT_DIR`, `--work-tree`). */
export function worktreeVerdict(ctx: Ctx, args: string[], dir: string): Verdict | undefined {
	const sub = args.find((a) => !a.startsWith("-"));
	if (sub === undefined || !["add", "remove", "move", "unlock"].includes(sub)) return undefined;
	const rest = args.slice(args.indexOf(sub) + 1);
	if (sub === "add") return addVerdict(ctx, rest, dir);
	const tree = ctx.treeAt(dir);
	if (!tree) return undefined;

	let force = 0;
	const positional: string[] = [];
	for (const a of rest) {
		if (a === "--force") force++;
		else if (/^-[a-z]+$/.test(a)) force += a.split("f").length - 1;
		else if (!a.startsWith("-")) positional.push(a);
	}
	const target = positional[0];
	if (target === undefined || unresolvable(target)) {
		// Targets from stdin (`xargs`), a variable or a glob: it may be anyone's worktree.
		return deny(
			ctx,
			"delete",
			`refused: \`git worktree ${sub}\` with a target the guard cannot read (a variable, a loop, a glob, a command substitution or stdin) may hit a worktree that is not yours. Name each worktree literally: git worktree ${sub} <dir>.`,
		);
	}
	const w = findWorktree(ctx, tree, target, dir);
	if (w === undefined) return undefined; // git reports the unknown worktree itself
	if (w === tree.main) return deny(ctx, "delete", `refused: ${w} is the primary checkout; \`git worktree ${sub}\` never applies to it.`);
	if (underScratch(ctx, w) || lockedByMe(ctx, tree, w)) return undefined;
	const lock = tree.locks.get(w);
	if (lock !== undefined) {
		const owner = lockOwner(lock);
		const by = owner ? `owned by ${owner}` : "locked by someone the guard does not know (a lock without `owner=`)";
		return deny(ctx, "delete", `refused: worktree ${w} is ${by}${lock ? `: "${lock}"` : ""}. Only its owner removes, moves or unlocks it; leave it, or ask the maintainer.`);
	}
	if (sub === "remove" && w !== ctx.tree()?.root) {
		return deny(
			ctx,
			"delete",
			`refused: worktree ${w} is not locked by your session, so it is not yours to remove: an unlocked worktree names no owner and someone may be working in it. Leave it, or ask the maintainer. One you created stays locked until you remove it, in one command: git worktree unlock <dir> && git worktree remove <dir>.`,
		);
	}
	if (sub === "remove" && force > 0) {
		return deny(ctx, "delete", `refused: \`git worktree remove --force\` on ${w} discards uncommitted work without asking. Drop --force: git refuses a dirty worktree on its own, and that is the answer to respect.`);
	}
	if (sub === "move") return deny(ctx, "write", `refused: ${w} is not locked by your session, so it is not yours to move. Leave it where it is.`);
	return undefined;
}
