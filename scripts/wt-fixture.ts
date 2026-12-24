// A real clone with an origin, for wt.test.ts and status.test.ts. Under the repository's target/, not the temp dir: the
// agent guard lets anyone remove a worktree in a temp dir, and the tests are about the ones it protects.
import { expect } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export interface Fixture {
	root: string;
	main: string;
	git(cwd: string, ...args: string[]): string;
	/** Writes `file` in the checkout `cwd` and commits it. */
	commit(cwd: string, file: string, text: string): void;
	remove(): void;
}

export function fixture(): Fixture {
	const base = join(import.meta.dir, "..", "target", "wt-tests");
	mkdirSync(base, { recursive: true });
	const root = realpathSync(mkdtempSync(join(base, "r-")));
	const main = join(root, "repo");
	const git = (cwd: string, ...args: string[]) => {
		const r = Bun.spawnSync(["git", ...args], { cwd, stdout: "pipe", stderr: "pipe" });
		expect(r.exitCode, `git ${args.join(" ")}: ${r.stderr}`).toBe(0);
		return r.stdout.toString().trim();
	};
	mkdirSync(main);
	git(root, "init", "-q", "--bare", "-b", "main", "origin.git");
	git(main, "init", "-q", "-b", "main");
	for (const [k, v] of [["user.name", "t"], ["user.email", "t@t"], ["commit.gpgsign", "false"], ["core.hooksPath", "/dev/null"]] as const) git(main, "config", k, v);
	// Numbered messages: the same change committed in the same second would otherwise be the same commit, and a squash must
	// not be one.
	let n = 0;
	const commit = (cwd: string, file: string, text: string) => {
		writeFileSync(join(cwd, file), text);
		git(cwd, "add", file);
		git(cwd, "commit", "-qm", `${file} ${n++}`);
	};
	commit(main, ".gitignore", "target/\n.env\nnode_modules/\n.atlas/\n");
	commit(main, "a.txt", "one\n");
	git(main, "remote", "add", "origin", join(root, "origin.git"));
	git(main, "push", "-q", "-u", "origin", "main");
	return { root, main, git, commit, remove: () => rmSync(root, { recursive: true, force: true }) };
}
