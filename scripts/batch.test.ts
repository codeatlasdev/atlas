// `bun run batch` against a real git repository with a bare `origin`: topic branches merge into the integrator's branch,
// the one conflict scripts/land-decide.ts knows resolves itself, any other is listed and left out without stopping the
// rest, and --dry-run reports the same without moving anything.
import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { regenerations } from "./batch.ts";
import { killedOn } from "./lib/signal-shim.ts";

const dir = mkdtempSync(join(tmpdir(), "batch-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

const git = (cwd: string, ...a: string[]) => {
	const r = Bun.spawnSync(["git", ...a], { cwd, stdout: "pipe", stderr: "pipe" });
	if (r.exitCode !== 0) throw new Error(`git ${a.join(" ")}: ${r.stderr.toString()}`);
	return r.stdout.toString().trim();
};
const put = (cwd: string, f: string, text: string) => {
	mkdirSync(join(cwd, f, ".."), { recursive: true });
	writeFileSync(join(cwd, f), text);
};
const commit = (cwd: string, message: string) => {
	git(cwd, "add", "-A");
	git(cwd, "commit", "-qm", message);
};

/** A clone on `feat/batch` with four pushed topic branches. */
function fixture() {
	const root = mkdtempSync(join(dir, "r-"));
	const origin = join(root, "origin.git");
	const wt = join(root, "wt");
	git(root, "init", "-q", "--bare", "-b", "main", origin);
	git(root, "clone", "-q", origin, wt);
	for (const [k, v] of [["user.name", "t"], ["user.email", "t@t"], ["commit.gpgsign", "false"], ["core.autocrlf", "false"]]) git(wt, "config", k!, v!);
	const page = (sha: string) => `---\nsource_sha: "${sha}"\n---\nolá\n`;
	put(wt, "docs/x.md", "one\n\n\n\nfive\n");
	put(wt, "docs/pt-BR/x.md", page("0000"));
	put(wt, "a.txt", "base\n");
	commit(wt, "base");
	git(wt, "push", "-q", "origin", "HEAD:main");
	const branch = (name: string, edit: () => void) => {
		git(wt, "checkout", "-qB", name, "origin/main");
		edit();
		commit(wt, name);
		git(wt, "push", "-q", "origin", name);
	};
	branch("t/first", () => {
		put(wt, "docs/x.md", "ONE\n\n\n\nfive\n");
		put(wt, "docs/pt-BR/x.md", page("1111"));
		put(wt, "a.txt", "first\n");
	});
	branch("t/sha", () => {
		put(wt, "docs/x.md", "one\n\n\n\nFIVE\n");
		put(wt, "docs/pt-BR/x.md", page("2222"));
	});
	branch("t/clash", () => put(wt, "a.txt", "clash\n"));
	branch("t/last", () => put(wt, "b.txt", "b\n"));
	git(wt, "checkout", "-qB", "feat/batch", "origin/main");
	return wt;
}

const BRANCHES = ["t/first", "t/sha", "t/clash", "t/last", "t/nope"];
const batch = (cwd: string, ...args: string[]) => batchWith(cwd, process.env.PATH!, ...args);
const batchWith = (cwd: string, PATH: string, ...args: string[]) => {
	const r = Bun.spawnSync([process.execPath, join(import.meta.dir, "batch.ts"), ...args], { cwd, env: { ...process.env, PATH }, stdout: "pipe", stderr: "pipe" });
	return { code: r.exitCode, out: r.stdout.toString(), err: r.stderr.toString() };
};
const statuses = (out: string) => (JSON.parse(out).branches as { branch: string; status: string; conflicts?: string[] }[]).map((b) => [b.branch, b.status, b.conflicts]);
const EXPECTED = [
	["t/first", "merged", undefined],
	["t/sha", "merged", undefined],
	["t/clash", "conflict", ["a.txt"]],
	["t/last", "merged", undefined],
	["t/nope", "missing", undefined],
];

describe("bun run batch", () => {
	test("merges what it can, resolves the source_sha conflict, lists the rest and goes on", () => {
		const wt = fixture();
		const r = batch(wt, "--json", ...BRANCHES);
		expect(r.code, r.err).toBe(1);
		expect(statuses(r.out)).toEqual(EXPECTED);
		expect(readFileSync(join(wt, "a.txt"), "utf8")).toBe("first\n");
		expect(readFileSync(join(wt, "b.txt"), "utf8")).toBe("b\n");
		expect(readFileSync(join(wt, "docs/pt-BR/x.md"), "utf8")).toBe(`---\nsource_sha: "${git(wt, "hash-object", "docs/x.md")}"\n---\nolá\n`);
		expect(git(wt, "status", "--porcelain")).toBe("");
		expect(git(wt, "log", "-1", "--format=%B")).toContain("Signed-off-by: t <t@t>");
	});

	test("--dry-run reports the same and moves nothing", () => {
		const wt = fixture();
		const head = git(wt, "rev-parse", "HEAD");
		const r = batch(wt, "--dry-run", "--json", ...BRANCHES);
		expect(statuses(r.out)).toEqual(EXPECTED);
		expect(git(wt, "rev-parse", "HEAD")).toBe(head);
		expect(git(wt, "status", "--porcelain")).toBe("");
	});

	test("refuses a dirty tree and refuses to run on main", () => {
		const wt = fixture();
		put(wt, "a.txt", "uncommitted\n");
		expect(batch(wt, "t/last")).toMatchObject({ code: 2, err: expect.stringContaining("uncommitted") });
		git(wt, "checkout", "-q", "--", "a.txt");
		git(wt, "checkout", "-qB", "main", "origin/main");
		expect(batch(wt, "t/last")).toMatchObject({ code: 2, err: expect.stringContaining("on main") });
	});

	test("says which generated files the merged paths call for", () => {
		expect(regenerations(["crates/atlas-core/src/x.rs"])).toEqual([]);
		expect(regenerations(["i18n/messages/common/en.json", "testdata/hostd/commands.json"]).map((r) => r.why)).toEqual(["i18n locks and baseline", "hostd protocol fixtures"]);
	});
});

// A git that the system kills (memory pressure, a shutdown) has no exit status: its answer is unknown, not "clean".
describe.skipIf(process.platform === "win32")("a git killed by a signal stops the batch and moves nothing", () => {
	for (const step of ["merge-tree", "read-tree", "hash-object", "update-index", "write-tree", "commit.gpgsign"]) {
		test(step, () => {
			const wt = fixture();
			const before = git(wt, "rev-parse", "HEAD");
			// merge-tree prints the tree before it is done: a partial answer that reads as a clean merge.
			const partial = step === "merge-tree" ? `echo ${git(wt, "rev-parse", "HEAD^{tree}")}` : "";
			const r = batchWith(wt, killedOn(dir, "git", step, partial), "t/first", "t/sha", "--json");
			expect(r.code).not.toBe(0);
			expect(r.out).not.toContain('"merged"');
			expect(r.err).toContain(`git ${step === "commit.gpgsign" ? "config" : step}`);
			expect(git(wt, "rev-parse", "HEAD")).toBe(before);
		});
	}
});
