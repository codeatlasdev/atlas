// Test fixture: a real repository with a primary checkout and two linked worktrees, in a temp dir.
import { mkdirSync, mkdtempSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export const GIT_ENV = { GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_SYSTEM: "/dev/null", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@codeatlas.com.br", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@codeatlas.com.br" };

export function git(cwd: string, ...args: string[]): string {
	const r = Bun.spawnSync(["git", ...args], { cwd, env: { ...process.env, ...GIT_ENV } });
	if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
	return r.stdout.toString().trim();
}

/**
 * `Bun.spawnSync` for a child whose exit code a test asserts on. A child that ended by a signal has no exit code
 * (`null`), and a test that compares it with the code it expects says only "Received: null": the runtime dying at start-up
 * under load (#1366) looks the same as a guard that let a call through. Here it throws, naming the signal and what the
 * child printed.
 */
export function runChild(cmd: string[], opts: Bun.SpawnOptions.OptionsObject<Bun.SpawnOptions.Writable, "pipe" | undefined, "pipe" | undefined>): Bun.SyncSubprocess<"pipe", "pipe"> {
	const p = Bun.spawnSync(cmd, opts);
	// Typed `number`, `null` at run time when a signal ended it.
	if (typeof p.exitCode === "number") return p;
	const timeout = p.exitedDueToTimeout ? ", after its timeout" : "";
	throw new Error(`${cmd.join(" ")} ended by ${p.signalCode ?? "unknown signal"}${timeout}, with no exit code (the process died; this is not a verdict). stderr:\n${p.stderr.toString()}`);
}

export interface Repo {
	base: string;
	/** The primary checkout, on branch `main`. */
	main: string;
	/** Linked worktrees on `feat/a` and `feat/b`. */
	a: string;
	b: string;
}

export function makeRepo(): Repo {
	// `.native`: on Windows only it expands 8.3 names (RUNNER~1), which git and the guard report in full.
	const base = realpathSync.native(mkdtempSync(join(tmpdir(), "guard-")));
	const main = join(base, "atlas");
	mkdirSync(join(main, "sub"), { recursive: true });
	git(main, "init", "-q", "-b", "main");
	git(main, "commit", "-q", "--allow-empty", "-m", "base");
	const a = join(base, "atlas-wt-a");
	const b = join(base, "atlas-wt-b");
	git(main, "worktree", "add", "-q", "-b", "feat/a", a);
	git(main, "worktree", "add", "-q", "-b", "feat/b", b);
	return { base, main, a, b };
}

/**
 * An omp session file as omp 19.8 writes it (a padded title line, the session header, then entries) and what
 * `ctx.sessionManager` answers for it.
 */
export function ompSession(dir: string, id: string, lineage: { parentSession?: string; forkTrigger?: string } = {}) {
	mkdirSync(dir, { recursive: true });
	const file = join(dir, `${id}.jsonl`);
	const header = { type: "session", version: 3, id, timestamp: "2026-12-21T00:00:00.000Z", cwd: dir, ...lineage };
	writeFileSync(file, `${JSON.stringify({ type: "title", v: 1, title: "", pad: " ".repeat(240) })}\n${JSON.stringify(header)}\n{"type":"custom","data":"${"x".repeat(100_000)}"}\n`);
	return { file, manager: { getSessionId: () => id, getHeader: () => header } };
}

/** A directory symlink (a junction on Windows, which needs no privilege). */
export function dirLink(target: string, link: string): void {
	symlinkSync(target, link, "junction");
}
