// bun run batch <branch…> [--dry-run] [--json]
// The integrator's step of the batch flow (.agents/skills/atlas-workflow): merges topic branches into the current
// branch, one after another, in a signed-off merge commit each. The mechanical conflict scripts/land-decide.ts knows (a
// pt-BR page's `source_sha:`) is resolved; a branch with any other is listed with its files and left out, and the rest
// go on. Then the generated files the merged paths call for are regenerated and committed. Each merge is computed with
// `git merge-tree`, so a conflict never touches the work tree and --dry-run is the same code without moving the branch.
// It never pushes. Exit 0: every branch is in; 1: one is not, or a regeneration failed; 2: usage.
import { existsSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { bash } from "./sh.ts";
import { englishOf, resolveSourceSha } from "./land-decide.ts";
import { NO_HAND_EDITS } from "./changelog-lint.ts";

/** What to run after merging `files`, in order. */
export function regenerations(files: string[]): { why: string; cmd: string }[] {
	const out: { why: string; cmd: string }[] = [];
	if (files.some((f) => f.startsWith("i18n/"))) out.push({ why: "i18n locks and baseline", cmd: "bun run i18n:fix" });
	if (files.includes("testdata/hostd/commands.json"))
		out.push({ why: "hostd protocol fixtures", cmd: "UPDATE_FIXTURES=1 atlas run --heavy -- cargo test -p atlas-host --lib --locked protocol_golden" });
	return out;
}

export interface Merged {
	branch: string;
	status: "merged" | "already" | "conflict" | "missing";
	sha?: string;
	/** Files resolved by the source_sha rule. */
	resolved?: string[];
	/** Files a person has to resolve. */
	conflicts?: string[];
}

let cwd = process.cwd();
function raw(args: string[], input?: string, env?: Record<string, string>) {
	const r = Bun.spawnSync(["git", ...args], { cwd, env: { ...process.env, ...env }, stdin: input === undefined ? "ignore" : new Blob([input]), stdout: "pipe", stderr: "pipe" });
	return { code: r.exitCode, out: r.stdout.toString(), err: r.stderr.toString().trim() };
}
/** The stdout of a git that must succeed. */
function run(args: string[], input?: string, env?: Record<string, string>): string {
	const r = raw(args, input, env);
	if (r.code !== 0) throw new Error(`git ${args[0]} failed: ${r.err || r.out || "killed by a signal"}`);
	return r.out;
}
const git = (...args: string[]) => run(args).trim();

/** `tree` with the source_sha conflicts resolved, or the files that stay conflicted. */
function resolveTree(tree: string, files: string[]): { tree: string; left: string[] } {
	const index = join(resolve(cwd, git("rev-parse", "--git-dir")), `atlas-batch.index.${process.pid}`);
	const env = { GIT_INDEX_FILE: index };
	const left: string[] = [];
	try {
		run(["read-tree", tree], undefined, env);
		for (const f of files) {
			const en = englishOf(f);
			const page = raw(["cat-file", "blob", `${tree}:${f}`]);
			const sha = en ? raw(["rev-parse", "--verify", "-q", `${tree}:${en}`]) : null;
			const fixed = page.code === 0 && sha?.code === 0 ? resolveSourceSha(page.out, sha.out.trim()) : null;
			if (fixed === null) {
				left.push(f);
				continue;
			}
			const blob = run(["hash-object", "-w", "--stdin"], fixed).trim();
			run(["update-index", "--cacheinfo", `100644,${blob},${f}`], undefined, env);
		}
		return { tree: left.length ? tree : run(["write-tree"], undefined, env).trim(), left };
	} finally {
		rmSync(index, { force: true });
	}
}

/** Merges `ref` onto `head` without touching the work tree: the merge commit, or why there is none. */
function mergeOne(head: string, branch: string, ref: string, into: string): { commit: string; result: Merged } {
	const sha = git("rev-parse", `${ref}^{commit}`);
	if (raw(["merge-base", "--is-ancestor", sha, head]).code === 0) return { commit: head, result: { branch, status: "already", sha } };
	const m = raw(["merge-tree", "--write-tree", "--name-only", "--no-messages", head, sha]);
	if (m.code !== 0 && m.code !== 1) throw new Error(`git merge-tree failed: ${m.err || "killed by a signal"}`);
	let [tree, ...files] = m.out.trim().split("\n") as [string, ...string[]];
	let resolved: string[] | undefined;
	if (m.code === 1) {
		const r = resolveTree(tree, files);
		if (r.left.length) return { commit: head, result: { branch, status: "conflict", sha, conflicts: r.left } };
		tree = r.tree;
		resolved = files;
	}
	const signer = git("var", "GIT_COMMITTER_IDENT").replace(/ \d+ [+-]\d{4}$/, "");
	// Exit 1: unset.
	const gpgsign = raw(["config", "--bool", "commit.gpgsign"]);
	if (gpgsign.code !== 0 && gpgsign.code !== 1) throw new Error(`git config failed: ${gpgsign.err || "killed by a signal"}`);
	const sign = gpgsign.out.trim() === "true" ? ["-S"] : [];
	const commit = git("commit-tree", ...sign, tree, "-p", head, "-p", sha, "-m", `Merge ${ref} into ${into}`, "-m", `Signed-off-by: ${signer}`);
	return { commit, result: { branch, status: "merged", sha, ...(resolved ? { resolved } : {}) } };
}

async function main(args: string[]): Promise<number> {
	const dry = args.includes("--dry-run");
	const json = args.includes("--json");
	const branches = args.filter((a) => !a.startsWith("--"));
	const usage = (why: string) => {
		console.error(`✗ ${why}`);
		return 2;
	};
	if (branches.length === 0) return usage("usage: bun run batch <branch…> [--dry-run] [--json]");
	cwd = git("rev-parse", "--show-toplevel");
	const into = git("rev-parse", "--abbrev-ref", "HEAD");
	if (into === "main" || into === "HEAD") return usage(`on ${into === "HEAD" ? "a detached head" : "main"}: check out the batch branch first`);
	if (git("status", "--porcelain", "--untracked-files=no") !== "") return usage("uncommitted changes: commit them first");
	if (raw(["remote", "get-url", "origin"]).code === 0) git("fetch", "--quiet", "--prune", "origin");

	const start = git("rev-parse", "HEAD");
	let head = start;
	const results: Merged[] = [];
	for (const branch of branches) {
		const ref = [`origin/${branch}`, branch].find((r) => raw(["rev-parse", "--verify", "-q", `${r}^{commit}`]).code === 0);
		if (!ref) {
			results.push({ branch, status: "missing" });
			continue;
		}
		const m = mergeOne(head, branch, ref, into);
		head = m.commit;
		results.push(m.result);
	}
	const files = head === start ? [] : git("diff", "--name-only", start, head).split("\n").filter(Boolean);
	const regenerate = regenerations(files);
	const failed: string[] = [];
	if (!dry && head !== start) {
		git("merge", "--quiet", "--ff-only", head);
		for (const r of regenerate) {
			const p = Bun.spawnSync([bash(), "-c", r.cmd], { cwd, stdout: json ? "pipe" : "inherit", stderr: "inherit" });
			if (p.exitCode !== 0) failed.push(r.cmd);
		}
		if (existsSync(join(cwd, "scripts", "changelog-lint.ts"))) {
			const lint = "bun scripts/changelog-lint.ts";
			if (Bun.spawnSync([bash(), "-c", lint], { cwd, stdout: "pipe", stderr: "inherit" }).exitCode !== 0) failed.push(lint);
		}
		if (failed.length === 0 && git("status", "--porcelain", "--untracked-files=no") !== "")
			git("commit", "--quiet", "--all", "--signoff", "-m", "chore: regenerate generated files after the batch merge");
	}

	const out = branches.length === results.filter((r) => r.status === "merged" || r.status === "already").length && failed.length === 0 ? 0 : 1;
	if (json) console.log(JSON.stringify({ into, dryRun: dry, head: dry ? start : git("rev-parse", "HEAD"), branches: results, regenerate, failed }, null, 2));
	else {
		for (const r of results) {
			const note = r.conflicts ? `: resolve by hand: ${r.conflicts.join(", ")} (git merge origin/${r.branch})` : r.resolved ? ` (source_sha resolved: ${r.resolved.join(", ")})` : "";
			console.log(`${r.status === "merged" || r.status === "already" ? "✓" : "✗"} ${r.branch}: ${dry && r.status === "merged" ? "would merge" : r.status}${note}`);
		}
		for (const r of regenerate) console.log(`${dry ? "would run" : "ran"} (${r.why}): ${r.cmd}`);
		if (results.some((r) => r.conflicts?.includes("CHANGELOG.md"))) console.log(NO_HAND_EDITS);
		for (const f of failed) console.log(`✗ failed, fix and commit: ${f}`);
		if (!dry) console.log("next: bun run check, then push and open the one pull request");
	}
	return out;
}

if (import.meta.main) process.exit(await main(process.argv.slice(2)));
