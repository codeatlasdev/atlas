// `update` against real git: a bare origin, a clone as the queue's checkout, the land worktree beside it.
import { afterEach, beforeEach, expect, test } from "bun:test";
import {
	mkdtempSync,
	mkdirSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type View, update } from "./land";

let base: string;
let origin: string;
let root: string;

function git(cwd: string, ...args: string[]): string {
	const r = Bun.spawnSync(["git", "-C", cwd, ...args], { stderr: "pipe" });
	if (r.exitCode !== 0)
		throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
	return r.stdout.toString().trim();
}

function commit(dir: string, files: Record<string, string>, message: string) {
	for (const [path, text] of Object.entries(files)) {
		mkdirSync(join(dir, path, ".."), { recursive: true });
		writeFileSync(join(dir, path), text);
	}
	git(dir, "add", "-A");
	git(dir, "commit", "-q", "-m", message);
}

const page = (sha: string, body: string) =>
	`---\ntitle: Guia\nsource_sha: "${sha}"\n---\n\n${body}\n`;
const view = (branch: string): View =>
	({
		number: 1,
		state: "OPEN",
		isDraft: false,
		mergeable: "MERGEABLE",
		headRefName: branch,
		headRefOid: "",
		baseRefName: "main",
		headRepositoryOwner: null,
	}) as View;

beforeEach(() => {
	base = mkdtempSync(join(tmpdir(), "land-"));
	origin = join(base, "origin.git");
	root = join(base, "repo");
	git(base, "init", "-q", "--bare", "-b", "main", origin);
	git(base, "clone", "-q", origin, root);
	// The land worktree shares this config: no signing key in a test, a fixed identity.
	for (const [k, v] of [
		["user.name", "Land Test"],
		["user.email", "land@test.invalid"],
		["commit.gpgsign", "false"],
	])
		git(root, "config", k, v);
	commit(
		root,
		{
			"docs/guide.md": "English v1\n",
			"docs/pt-BR/guide.md": page("1111", "Português v1"),
			"scripts/changelog-lint.ts": "process.exit(0);\n",
		},
		"base",
	);
	git(root, "push", "-q", "origin", "main");
});

afterEach(() => rmSync(base, { recursive: true, force: true }));

test("a branch behind main gets main merged in, a source_sha conflict resolved to the merged English, and is pushed", async () => {
	git(root, "checkout", "-q", "-b", "feat/x");
	commit(
		root,
		{ "docs/pt-BR/guide.md": page("2222", "Português v1") },
		"branch touches the pt-BR page",
	);
	git(root, "push", "-q", "origin", "feat/x");
	git(root, "checkout", "-q", "main");
	commit(
		root,
		{
			"docs/guide.md": "English v2\n",
			"docs/pt-BR/guide.md": page("3333", "Português v1"),
		},
		"main moves",
	);
	git(root, "push", "-q", "origin", "main");

	expect(await update(view("feat/x"), root)).toBeNull();

	git(root, "fetch", "-q", "origin");
	const head = "origin/feat/x";
	expect(git(root, "log", "-1", "--format=%s", head)).toBe(
		"Merge origin/main into feat/x",
	);
	expect(git(root, "log", "-1", "--format=%b", head)).toContain(
		"Signed-off-by: Land Test <land@test.invalid>",
	);
	expect(git(root, "merge-base", "--is-ancestor", "origin/main", head)).toBe(
		"",
	);
	const english = git(root, "rev-parse", `${head}:docs/guide.md`);
	expect(git(root, "show", `${head}:docs/pt-BR/guide.md`)).toBe(
		page(english, "Português v1").trim(),
	);
});

test("any other conflict is refused, named, and nothing is pushed", async () => {
	git(root, "checkout", "-q", "-b", "feat/y");
	commit(
		root,
		{ "docs/pt-BR/guide.md": page("2222", "Português do branch") },
		"branch edits the text",
	);
	git(root, "push", "-q", "origin", "feat/y");
	const before = git(root, "rev-parse", "origin/feat/y");
	git(root, "checkout", "-q", "main");
	commit(
		root,
		{ "docs/pt-BR/guide.md": page("3333", "Português de main") },
		"main edits the text",
	);
	git(root, "push", "-q", "origin", "main");

	expect(await update(view("feat/y"), root)).toBe(
		"conflicts to resolve by hand: docs/pt-BR/guide.md",
	);

	git(root, "fetch", "-q", "origin");
	expect(git(root, "rev-parse", "origin/feat/y")).toBe(before);
	// The land worktree is left clean for the next PR.
	expect(git(join(base, "repo-land"), "status", "--porcelain")).toBe("");
});

test("a merge that breaks the changelog lint is not pushed", async () => {
	git(root, "checkout", "-q", "-b", "feat/z");
	commit(root, { "src.txt": "z\n" }, "branch");
	git(root, "push", "-q", "origin", "feat/z");
	git(root, "checkout", "-q", "main");
	commit(
		root,
		{
			"scripts/changelog-lint.ts":
				'console.log("duplicate entry"); process.exit(1);\n',
		},
		"lint fails",
	);
	git(root, "push", "-q", "origin", "main");
	const before = git(root, "rev-parse", "origin/feat/z");

	expect(await update(view("feat/z"), root)).toBe(
		"the merge breaks CHANGELOG.md: duplicate entry",
	);

	git(root, "fetch", "-q", "origin");
	expect(git(root, "rev-parse", "origin/feat/z")).toBe(before);
	expect(
		readFileSync(join(base, "repo-land", "src.txt"), "utf8").replaceAll(
			"\r\n",
			"\n",
		),
	).toBe("z\n");
});

test("the lint reads the merged CHANGELOG.md, not the one in the directory land runs from", async () => {
	// The lint reads its argument, else ./CHANGELOG.md, like scripts/changelog-lint.ts.
	const lint =
		'const t = require("node:fs").readFileSync(process.argv[2] ?? "CHANGELOG.md", "utf8");\n' +
		'if (t.includes("stale")) { console.log("stale entry"); process.exit(1); }\n';
	commit(root, { "scripts/changelog-lint.ts": lint, "CHANGELOG.md": "stale\n" }, "old changelog");
	git(root, "push", "-q", "origin", "main");
	git(root, "checkout", "-q", "-b", "feat/w");
	commit(root, { "src.txt": "w\n" }, "branch");
	git(root, "push", "-q", "origin", "feat/w");
	git(root, "checkout", "-q", "main");
	commit(root, { "CHANGELOG.md": "fresh\n" }, "main fixes the changelog");
	git(root, "push", "-q", "origin", "main");
	// The queue's own checkout still holds the old changelog, as a long-lived queue worktree does.
	git(root, "checkout", "-q", "feat/w");

	const cwd = process.cwd();
	process.chdir(root);
	try {
		expect(await update(view("feat/w"), root)).toBeNull();
	} finally {
		process.chdir(cwd);
	}
});

test("the merge worktree is locked, and one whose directory was lost is made again", async () => {
	for (const name of ["feat/one", "feat/two"]) {
		git(root, "checkout", "-q", "-b", name, "main");
		commit(root, { [`${name}.txt`]: "x\n" }, name);
		git(root, "push", "-q", "origin", name);
	}
	git(root, "checkout", "-q", "main");
	expect(await update(view("feat/one"), root)).toBeNull();
	expect(git(root, "worktree", "list", "--porcelain")).toContain("locked owner=app:atlas land queue");
	rmSync(`${root}-land`, { recursive: true, force: true });
	expect(await update(view("feat/two"), root)).toBeNull();
});
