import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const SCRIPT = join(import.meta.dir, "format-pushed.ts");
const NONE = "0".repeat(40);
const TS = "apps/desktop/src/lib/a.ts";
let repo: string;

function git(...args: string[]): string {
	const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { cwd: repo });
	if (r.exitCode !== 0) throw new Error(r.stderr.toString());
	return r.stdout.toString().trim();
}
function put(path: string, text: string) {
	mkdirSync(dirname(join(repo, path)), { recursive: true });
	writeFileSync(join(repo, path), text);
}
function commit(path: string, text: string): string {
	put(path, text);
	git("add", path);
	git("commit", "-qm", "c");
	return git("rev-parse", "HEAD");
}
/** What git's pre-push hook hands over: `<local ref> <local sha> <remote ref> <remote sha>`. */
function push(local: string, remote: string) {
	const r = Bun.spawnSync(["bun", SCRIPT], { cwd: repo, stdin: Buffer.from(`refs/heads/x ${local} refs/heads/x ${remote}\n`) });
	return { code: r.exitCode, err: r.stderr.toString() };
}

beforeAll(() => {
	repo = mkdtempSync(join(tmpdir(), "format-pushed-"));
	git("init", "-q", "-b", "main");
	commit("README.md", "x\n");
	git("update-ref", "refs/remotes/origin/main", "HEAD");
});
afterAll(() => rmSync(repo, { recursive: true, force: true }));

describe("a push is refused over the format of what it sends", () => {
	test("the commit is judged, not the working tree, and the message has the command that fixes it", () => {
		const bad = commit(TS, "export const a = {b:1}\n");
		put(TS, "export const a = { b: 1 };\n");
		const r = push(bad, NONE);
		expect(r.code).toBe(1);
		expect(r.err).toContain("bunx prettier --write src/lib/a.ts");
		// Fixed and committed, the same branch goes through; the bad commit in between does not matter.
		git("add", TS);
		git("commit", "-qm", "fix");
		expect(push(git("rev-parse", "HEAD"), NONE).code).toBe(0);
	});

	test("Rust files are judged with rustfmt", () => {
		const before = git("rev-parse", "HEAD");
		const r = push(commit("crates/x/src/a.rs", "mod gone;\nfn  main( ) {}\n"), before);
		expect(r.code).toBe(1);
		expect(r.err).toContain("cargo fmt --all");
		expect(push(commit("crates/x/src/a.rs", "mod gone;\nfn main() {}\n"), before).code).toBe(0);
	});

	test("only what this push adds is judged: files already on the remote, ignored ones and deleted ones are not", () => {
		const old = commit("apps/desktop/src/lib/old.ts", "export const o = {b:1}\n");
		const next = commit("apps/desktop/src/lib/__fixtures__/f.json", '{"a":[1,\n2]}\n');
		expect(push(next, old)).toEqual({ code: 0, err: "" });
		git("rm", "-q", "apps/desktop/src/lib/old.ts");
		git("commit", "-qm", "rm");
		expect(push(git("rev-parse", "HEAD"), next).code).toBe(0);
		expect(push(NONE, next).code).toBe(0);
	});
});
