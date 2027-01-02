// The one next command of a `bun run status` row (scripts/status.ts): pure, table-tested in status.test.ts.
// Local facts first (work that exists only here, then whether it can merge), then GitHub's. `needsPerson`: nothing
// moves this row unless a person (or whoever owns it) acts; it drives the exit code.

export interface Ci {
	state: "green" | "running" | "red" | "lost" | "cancelled" | "none";
	/** The commit these checks ran on. */
	head: string;
	/** Jobs not finished. */
	pending: string[];
	done: number;
	total: number;
	/** Red: the failing job and its first error line. */
	job?: string;
	line?: string;
	runId?: number;
	/** The run left macOS out (`-f macos=false`): it does not count for a merge. */
	partial?: boolean;
	minutes?: number;
}

export interface Facts {
	branch?: string;
	/** `undefined`: a pull request with no worktree here. */
	worktree?: {
		path: string;
		main: boolean;
		lock?: string;
		mine: boolean;
		processes: number | null;
		dirty: number | null;
		unpushed: number | null;
	};
	behind: number | null;
	conflicts: string[] | null;
	onMain: "new" | "yes" | "no" | null;
	pr?: { number: number; isDraft: boolean; mergeable: "MERGEABLE" | "CONFLICTING" | "UNKNOWN" };
	ci?: Ci;
	/** GitHub could not be read: no pull request or CI here means nothing. */
	blind: boolean;
}

export interface Next {
	next: string | null;
	why: string;
	needsPerson: boolean;
}

const say = (next: string | null, why: string, needsPerson = false): Next => ({ next, why, needsPerson });
const q = (s: string) => (/^[\w@%+=:,./~-]+$/.test(s) ? s : `'${s.replaceAll("'", "'\\''")}'`);

export function decideNext(f: Facts): Next {
	const w = f.worktree;
	const b = f.branch;
	const at = w && `git -C ${q(w.path)}`;
	// Locked by nobody and no process inside: whatever is unsaved here, no one is coming back for it.
	const orphan = w !== undefined && w.lock === undefined && w.processes === 0;
	if (w) {
		if (w.dirty === null) return say(`${at} status`, "git could not read this worktree", true);
		if (w.dirty > 0) return say(`${at} status`, `${w.dirty} uncommitted`, orphan && !w.main);
		if (w.main) return say(null, "the primary checkout");
		if (f.onMain === "new" || f.onMain === "yes") {
			const what = f.onMain === "new" ? "no commit of its own" : "its content is on main";
			if (w.lock !== undefined && !w.mine) return say(null, `${what}; its owner removes it`);
			if (f.onMain === "new" && w.mine) return say(null, `${what} yet`);
			return say(b ? `bun run wt:done ${q(b)}` : `bun run wt:done ${q(w.path)}`, what);
		}
		if (!b) return say(`${at} log --oneline origin/main..HEAD`, "detached head with commits not on main", orphan);
	}
	const branch = q(b ?? "");
	const conflicting = (f.conflicts?.length ?? 0) > 0 || f.pr?.mergeable === "CONFLICTING";
	if (conflicting) {
		const files = f.conflicts?.length ? `: ${f.conflicts.slice(0, 3).join(", ")}${f.conflicts.length > 3 ? ` and ${f.conflicts.length - 3} more` : ""}` : "";
		return say(w ? `${at} merge origin/main` : `bun run wt:new ${branch}`, `conflicts with main${files}`, true);
	}
	if (w?.unpushed) return say(`${at} push -u origin ${branch}`, `${w.unpushed} unpushed`, orphan);
	if (f.blind) return say("gh auth status", "could not read GitHub", false);
	const ci = f.ci;
	const n = f.pr?.number;
	if (ci?.state === "red") return say(`bun run ci:fails ${n ? `--pr ${n}` : `--branch ${branch}`}`, `red: ${ci.job ?? "?"}`, true);
	if (ci?.state === "lost" || ci?.state === "cancelled")
		return say(ci.runId ? `gh run rerun ${ci.runId} --failed` : `bun run ci:fails --branch ${branch}`, ci.state === "lost" ? "a runner was lost, not the change" : "the run was cancelled");
	if (ci?.state === "running") return say(n ? `gh pr checks ${n}` : `gh run view ${ci.runId}`, `CI running: ${ci.done}/${ci.total} done`);
	if (n) {
		if (ci?.state !== "green") return say(`gh pr checks ${n}`, "no checks on this head yet");
		if (ci.partial) return say(`gh workflow run CI --ref ${branch}`, "only a run without macOS: it does not count for a merge");
		if (f.pr!.isDraft) return say(`gh pr ready ${n}`, "green draft", true);
		if (f.behind) return say(`bun run land add ${n}`, `green but ${f.behind} behind main`);
		return say(`bun run pr:merge ${n} --dry-run --json`, "green and up to date: a maintainer merges it", true);
	}
	if (!b) return say(null, "");
	if (!ci) return say(`gh run list --branch ${branch}`, "could not read its CI");
	if (ci.state === "green") return say(`gh pr create --draft --fill --head ${branch}`, "green, no pull request");
	return say("bun run check:changed", "pushed, no pull request: in its worktree, then gh pr create");
}
