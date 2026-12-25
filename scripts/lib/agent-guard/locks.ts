// Worktree locks: who owns a locked worktree, read from git (`git worktree list --porcelain -z`), never from guessed
// files. The reason grammar is shared with Atlas's own Rust code (`atlas_core::worktree_lock`); both test suites read
// `testdata/worktree-lock-reasons.json`.
import { closeSync, lstatSync, openSync, readFileSync, readSync } from "node:fs";
import { dirname, join } from "node:path";
import { inside } from "./paths";

/**
 * Owner of a lock reason: `owner=session:<id>` (an agent session) or `owner=app:atlas` (Atlas itself), optionally followed
 * by a space and free text. Anything else, a human's lock included, belongs to nobody the guard knows.
 */
export function lockOwner(reason: string): string | undefined {
	return /^owner=(session:\S+|app:atlas)(?:\s|$)/.exec(reason)?.[1];
}

/** What omp's `ctx.sessionManager` tells about a session. */
export interface SessionSource {
	getSessionId?(): string | undefined;
	getHeader?(): { id?: string; parentSession?: string; forkTrigger?: string } | null | undefined;
}

const CHAIN_LIMIT = 8;

/** The header entry of a session file (after the padded title line): only the start of the file is read. */
export function sessionHeader(file: string): { type?: string; id?: string; parentSession?: string; forkTrigger?: string } {
	const fd = openSync(file, "r");
	try {
		const buf = Buffer.alloc(16 * 1024);
		for (const line of buf.toString("utf8", 0, readSync(fd, buf, 0, buf.length, 0)).split("\n", 3)) {
			const entry = JSON.parse(line);
			if (entry.type === "session") return entry;
		}
		throw new Error(`no session header in ${file}`);
	} finally {
		closeSync(fd);
	}
}

/**
 * The session that owns the worktrees an omp agent creates: its own, or for a `task` subagent the root session of the
 * chain (`parentSession` followed only while `forkTrigger` is `task`), so the session that spawned it can remove what it
 * left. A user's fork is another session. Anything unreadable leaves the session's own id.
 */
export function rootSession(manager: SessionSource | undefined): string | undefined {
	const own = manager?.getSessionId?.();
	try {
		let header = manager?.getHeader?.();
		let id = own;
		for (let depth = 0; header?.forkTrigger === "task"; depth++) {
			if (depth === CHAIN_LIMIT || !header.parentSession) return own;
			header = sessionHeader(header.parentSession);
			if (!header.id) return own;
			id = header.id;
		}
		return id;
	} catch {
		return own;
	}
}

/** The lock reason an agent session gives the worktrees it creates. */
export function sessionReason(session: string, text = ""): string {
	return `owner=session:${session}${text ? ` ${text}` : ""}`;
}

export interface WorktreeEntry {
	path: string;
	/** `undefined` when the worktree is not locked; `""` when it is locked without a reason. */
	lock?: string;
}

/** `git worktree list --porcelain` (with `-z`: fields end in NUL, entries in an empty field; without: lines). */
export function parseWorktreeList(out: string, nul: boolean): WorktreeEntry[] {
	const entries: WorktreeEntry[] = [];
	for (const line of out.split(nul ? "\0" : "\n")) {
		if (line.startsWith("worktree ")) entries.push({ path: line.slice("worktree ".length) });
		else if (line === "locked" || line.startsWith("locked ")) {
			const last = entries[entries.length - 1];
			if (last) last.lock = line.slice("locked ".length);
		}
	}
	return entries;
}

/**
 * The checkout (among `all`) whose git data directory is `gitDir`, or one of its files: `<main>/.git` belongs to the
 * primary checkout, `<main>/.git/worktrees/<name>` to the linked worktree its `gitdir` file points back to.
 */
export function checkoutOfGitDir(gitDir: string, all: string[], resolve: (p: string, base: string) => string): string | undefined {
	for (const w of all) {
		const dot = join(w, ".git");
		try {
			if (lstatSync(dot).isDirectory()) {
				if (inside(dot, gitDir) && !inside(join(dot, "worktrees"), gitDir)) return w;
				continue;
			}
			const target = /^gitdir:\s*(.+)$/m.exec(readFileSync(dot, "utf8"))?.[1]?.trim();
			if (target && inside(resolve(target, dirname(dot)), gitDir)) return w;
		} catch {
			// no such checkout any more
		}
	}
	return undefined;
}
