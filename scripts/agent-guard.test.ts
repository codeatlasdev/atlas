import { describe, expect, spyOn, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { type Action, type Ctx, parseOverride, realCtx } from "./lib/agent-guard/context";
import { type Call, decide, type Verdict } from "./lib/agent-guard/decide";
import { dirLink, git, makeRepo, ompSession } from "./lib/agent-guard/fixture";
import { lockOwner, rootSession } from "./lib/agent-guard/locks";
import { fromHook, fromOmp, hookSession } from "./lib/agent-guard/payload";
import { decidePush, parsePushLines } from "./lib/agent-guard/prepush";
import { fromMsys } from "./lib/agent-guard/paths";
import { parseShell } from "./lib/agent-guard/shell";
import { CLAUDE_CLASSIFIED, CLAUDE_DECIDED, CODEX_DECIDED, OMP_CLASSIFIED, OMP_DECIDED } from "./lib/agent-guard/tools";

// The guard decides on a real repository (primary checkout + two linked worktrees), because the rules are about where
// paths really land: symlinks, `..`, other worktrees. The session runs in worktree `a`, like an agent does.
// The developer's own global git config may grant actions on this machine (`atlas.maintainerOk`): the rules are tested
// without it, and the grant with a config file of its own.
process.env.GIT_CONFIG_GLOBAL = "/dev/null";
const r = makeRepo();
const ctxA = (env: Record<string, string> = {}) => realCtx(r.a, env);
const write = (path: string, ctx = ctxA()) => decide({ kind: "write", paths: [path] }, ctx);
// Shell text: a backslash escapes, so on Windows the absolute paths in a command are written with slashes, as Git Bash does.
const slashed = (command: string) =>
	process.platform !== "win32"
		? command
		: [r.base, tmpdir()].reduce((c, root) => c.replace(new RegExp(`${root.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&")}[^\\s'"]*`, "g"), (m) => m.replaceAll("\\", "/")), command);
const bash = (command: string, ctx = ctxA()) => decide({ kind: "bash", command: slashed(command) }, ctx);

describe("file writes", () => {
	test("inside your own worktree is allowed, existing or new, however deep", () => {
		expect(write(join(r.a, "sub", "x.rs")).allow).toBe(true);
		expect(write(join(r.a, "new", "deeper", "x.rs")).allow).toBe(true);
		expect(write("relative/x.rs").allow).toBe(true); // relative to the session cwd
		expect(write("sub/../x.rs").allow).toBe(true);
	});

	test("the main checkout is refused and the message names the path to use instead", () => {
		const v = write(join(r.main, "sub", "x.rs"));
		expect(v.allow).toBe(false);
		if (v.allow) return;
		expect(v.action).toBe("write");
		expect(v.message).toContain(`refused: ${join(r.main, "sub", "x.rs")} is in the main checkout ${r.main}`);
		expect(v.message).toContain(`use the absolute path under your worktree: ${join(r.a, "sub", "x.rs")}`);
	});

	test("another agent's worktree is refused", () => {
		const v = write(join(r.b, "x.rs"));
		expect(v.allow).toBe(false);
		if (!v.allow) expect(v.message).toContain(`is in another worktree ${r.b}`);
	});

	test("`..` that climbs out of the worktree is refused, lexically and through a relative path", () => {
		expect(write(`${r.a}/../atlas/x.rs`).allow).toBe(false);
		expect(write("../atlas-wt-b/x.rs").allow).toBe(false);
		expect(write("sub/../../atlas/x.rs").allow).toBe(false);
	});

	test("a symlink inside the worktree that points at the main checkout does not launder the write", () => {
		dirLink(r.main, join(r.a, "viamain"));
		expect(write(join(r.a, "viamain", "x.rs")).allow).toBe(false);
		expect(write("viamain/sub/x.rs").allow).toBe(false);
	});

	test("`link/..` goes to the link target's parent, not back into the worktree", () => {
		dirLink(join(r.main, "sub"), join(r.a, "viasub"));
		// Lexically viasub/../x.rs is <a>/x.rs; the kernel resolves it to <main>/x.rs.
		expect(write(`${r.a}/viasub/../x.rs`).allow).toBe(false);
	});

	test.skipIf(process.platform === "win32")("a dangling symlink to a main-checkout file is followed", () => {
		symlinkSync(join(r.main, "not-yet.rs"), join(r.a, "dangling.rs"));
		expect(write(join(r.a, "dangling.rs")).allow).toBe(false);
	});

	test("a symlink that stays inside the worktree is fine", () => {
		dirLink(join(r.a, "sub"), join(r.a, "alias"));
		expect(write(join(r.a, "alias", "x.rs")).allow).toBe(true);
	});

	test("temp dirs are allowed, an unrelated directory is not", () => {
		expect(write(join(tmpdir(), "guard-scratch", "x.txt")).allow).toBe(true);
		const v = write(join(homedir(), "Documents", "notes.txt"), { ...ctxA(), scratch: [] });
		expect(v.allow).toBe(false);
		if (!v.allow) expect(v.message).toContain(`outside your worktree ${r.a}`);
	});

	test("git's own data in the worktree (hooks, config) is not edited as a file", () => {
		expect(write(join(r.a, ".git")).allow).toBe(false);
		expect(write(join(r.main, ".git", "hooks", "pre-push")).allow).toBe(false);
	});

	test("the maintainer override lifts exactly the write rule, per action or all", () => {
		expect(write(join(r.main, "x.rs"), ctxA({ ATLAS_MAINTAINER_OK: "write" })).allow).toBe(true);
		expect(write(join(r.main, "x.rs"), ctxA({ ATLAS_MAINTAINER_OK: "push,merge" })).allow).toBe(false);
		expect(write(join(r.main, "x.rs"), ctxA({ ATLAS_MAINTAINER_OK: "all" })).allow).toBe(true);
	});

	test("session in the primary checkout: free by default, refused after `git config atlas.agentWrites deny`", () => {
		const inMain = () => realCtx(r.main, {});
		expect(write(join(r.main, "x.rs"), inMain()).allow).toBe(true);
		git(r.main, "config", "atlas.agentWrites", "deny");
		try {
			const v = write(join(r.main, "sub", "x.rs"), inMain());
			expect(v.allow).toBe(false);
			if (!v.allow) expect(v.message).toContain('git worktree add --lock --reason "owner=session:<your-session-id> <short-name>" -b <type/short-desc>');
			expect(write(join(r.a, "x.rs"), inMain()).allow).toBe(true); // a worktree is where the work goes
			expect(bash(`echo x > ${join(r.main, "y.txt")}`, inMain()).allow).toBe(false);
			expect(bash("git commit -am x", inMain()).allow).toBe(false);
			expect(bash(`git -C ${r.main} worktree add -b feat/c ${join(r.base, "c")} origin/main`, inMain()).allow).toBe(true);
		} finally {
			git(r.main, "config", "--unset", "atlas.agentWrites");
		}
	});

	test("outside a git repository the guard has no opinion", () => {
		expect(write(join(homedir(), "x"), realCtx(tmpdir(), {})).allow).toBe(true);
	});
});

const denied: [string, string][] = [
	// pushes to main and release branches
	["git push origin main", "push"],
	["git push origin HEAD:main", "push"],
	["git push origin feat/a:release/1.5", "push"],
	["git push origin refs/heads/main", "push"],
	["git push -u origin master", "push"],
	["git push --all", "push"],
	["git push --mirror origin", "push"],
	["git push --no-verify origin feat/a", "push"],
	[`git -C ${r.main} push`, "push"], // current branch there is main
	["git -c core.hooksPath=/dev/null push origin feat/a", "push"],
	// force
	["git push --force", "force-push"],
	["git push -f origin feat/a", "force-push"],
	["git push --force-with-lease origin feat/a", "force-push"],
	["git push origin +feat/a", "force-push"],
	["git push -fu origin feat/a", "force-push"],
	// delete
	["git push --delete origin feat/a", "delete"],
	["git push origin :feat/a", "delete"],
	["git push origin --delete v1.0.0", "delete"],
	["git branch -D feat/a", "delete"],
	["git branch -d feat/a", "delete"],
	["git branch --delete feat/a", "delete"],
	["git tag -d v1.0.0", "delete"],
	["git tag -f v1.0.0", "delete"],
	["git update-ref -d refs/heads/feat/a", "delete"],
	["gh api -X DELETE repos/codeatlasdev/atlas/git/refs/heads/feat/a", "delete"],
	// merge
	["gh pr merge 5 --squash", "merge"],
	// the repo's own merge script runs `gh pr merge` in a subprocess, invisible in the command text
	["bun run pr:merge 5", "merge"],
	["bun run pr:merge 5 --squash", "merge"],
	["bun scripts/pr-merge.ts 5", "merge"],
	["npm run pr:merge -- 5", "merge"],
	["cd . && bun run pr:merge 5", "merge"],
	["gh pr merge --admin 5", "merge"],
	["gh pr merge --auto --squash", "merge"],
	["gh api -X PUT repos/codeatlasdev/atlas/pulls/5/merge", "merge"],
	["gh api graphql -f query='mutation { mergePullRequest(input: {pullRequestId: \"x\"}) { clientMutationId } }'", "merge"],
	// stash
	["git stash", "stash"],
	["git stash pop", "stash"],
	["git stash push -u -m wip", "stash"],
	["git stash apply", "stash"],
	["git stash drop", "stash"],
	// tampering with the guards
	["git config core.hooksPath /dev/null", "config"],
	["git config --global core.hooksPath ''", "config"],
	["git config --unset atlas.agentWrites", "config"],
	// `atlas.agentGuard` and `core.hooksPath` also decide whether the user-level loaders run this repository's guard
	["git config atlas.agentGuard false", "config"],
	["git config --unset atlas.agentGuard", "config"],
	["git config set atlas.agentGuard false", "config"],
	["git config unset core.hooksPath", "config"],
	["git config --remove-section atlas", "config"],
	// writes outside the worktree through the shell
	[`echo hi > ${join(r.main, "a.txt")}`, "write"],
	[`echo hi >> ${join(r.main, "a.txt")}`, "write"],
	[`cargo test 2>&1 | tee ${join(r.main, "log.txt")}`, "write"],
	[`echo hi | tee -a ${join(r.b, "log.txt")}`, "write"],
	[`cat <<EOF > ${join(r.main, "a.txt")}\nbody\nEOF`, "write"],
	[`echo hi &> ${join(r.main, "a.txt")}`, "write"],
	["echo hi > ../atlas/a.txt", "write"],
	[`cp x ${join(r.main, "y")}`, "write"],
	[`cp -t ${r.main} x`, "write"],
	[`mv a ${join(r.main, "b")}`, "write"],
	[`rm -rf ${join(r.main, "crates")}`, "write"],
	[`rm -rf ${r.main}/crates/*.rs`, "write"],
	[`mkdir -p ${join(r.b, "d")}`, "write"],
	[`touch ${join(r.main, "t")}`, "write"],
	[`dd if=/dev/zero of=${join(r.main, "z")} count=1`, "write"],
	[`cd ${r.main} && ls`, "write"],
	[`pushd ${r.main}`, "write"],
	[`cd ${r.b}`, "write"],
	[`cd ${r.main}/sub && git add -A`, "write"],
	[`git -C ${r.main} commit -am x`, "write"],
	[`git -C ${r.main} checkout -b y`, "write"],
	[`cd ${r.main}`, "write"],
	// the same commands hidden one level down
	["bash -c 'git push origin main'", "push"],
	["sh -lc \"gh pr merge 5\"", "merge"],
	["FOO=1 BAR=2 git push origin main", "push"],
	["env git push origin main", "push"],
	["sudo -u root git stash", "stash"],
	["nice -n 15 git push --force", "force-push"],
	["atlas run --heavy -- git push origin main", "push"],
	["bun scripts/heavy.ts git push origin main", "push"],
	["echo $(git push origin main)", "push"],
	["echo `git stash`", "stash"],
	["true && git push origin main", "push"],
	["false || git stash", "stash"],
	["ls; git push origin main", "push"],
	["eval 'git push origin main'", "push"],
	["git -C . push origin main", "push"],
	["git --no-pager -c color.ui=never push origin main", "push"],
	["/usr/bin/git push origin main", "push"],
];

const allowed = [
	"git push",
	"git push -u origin feat/a",
	"git push origin feat/a",
	"git push origin HEAD:feat/a",
	"git push origin HEAD",
	"git push --tags",
	"git push origin v1.0.0",
	"git fetch origin main",
	"git pull --rebase origin main",
	"git checkout -b feat/c origin/main",
	"git commit -s -m 'fix: x'",
	"git stash list",
	"git stash show",
	"git branch -a",
	"git branch --list 'feat/*'",
	"git branch --show-current",
	"git tag -l",
	"git tag -a v1.0.0 -m x",
	"git config --get core.hooksPath",
	"git config get core.hooksPath",
	"git config --get atlas.agentGuard",
	"git config user.name",
	"git log --oneline -3",
	`git -C ${r.a} status`,
	`git -C ${r.main} log -1`,
	`git -C ${r.main} fetch -q origin`,
	`git -C ${r.main} worktree add -b feat/c ${join(r.base, "c")} origin/main`,
	"gh pr create --draft --title x --body y",
	"gh pr view 5",
	"gh pr checks 5",
	"gh pr ready 5",
	"gh api repos/codeatlasdev/atlas/pulls/5",
	"gh run view 1 --json status",
	"bun run check",
	"bun run pr:merge 5 --dry-run",
	"bun scripts/pr-merge.ts 5 --dry-run",
	"cargo build 2>&1 | tail -5",
	"echo hi > out.txt",
	"echo hi >> sub/out.txt",
	`echo hi > ${join(r.a, "out.txt")}`,
	"echo hi > /dev/null 2>&1",
	"echo hi 1>&2",
	"echo hi >&2",
	"cat <(echo a) > /dev/null",
	`echo hi > ${join(tmpdir(), "x.txt")}`,
	"echo hi > $TMPDIR/x.txt", // cannot be resolved statically: no opinion
	`echo hi | tee ${join(tmpdir(), "x.txt")}`,
	"cp x y",
	`cp ${join(r.main, "README.md")} ${join(r.a, "README.md")}`, // reading from the main checkout is fine
	`rm -rf ${join(r.a, "target")}`,
	`rm -rf ${join(tmpdir(), "x")}`,
	`mkdir -p ${join(r.a, "d")} && cd ${join(r.a, "d")} && ls`,
	`cd ${r.a}/sub && git add -A`,
	`cd ${tmpdir()} && ls`,
	`cd ${r.a}`,
	`cat ${join(r.main, "README.md")}`,
	`ls ${r.main}`,
	// words that only mention the dangerous commands
	"git commit -m 'git push origin main'",
	'echo "gh pr merge 5"',
	"grep -rn 'git stash' docs",
	"echo git push --force",
	`cat <<'EOF' > notes.md\ngit push origin main\ngit stash\ngh pr merge 5\nEOF`,
	"# git push origin main",
	"rsync -a host:/srv/x ./x",
	"scp file host:/srv/x",
];

describe("shell commands", () => {
	for (const [command, action] of denied) {
		test(`denied (${action}): ${command.replace(/\n/g, "\\n")}`, () => {
			const v = bash(command);
			expect(v.allow).toBe(false);
			if (!v.allow) {
				expect(v.action).toBe(action as typeof v.action);
				expect(v.message).toStartWith("refused:");
			}
		});
	}
	for (const command of allowed) {
		test(`allowed: ${command.replace(/\n/g, "\\n")}`, () => {
			expect(bash(command).allow).toBe(true);
		});
	}

	test("on branch main a bare `git push` goes to main and is refused", () => {
		const onMain = realCtx(r.main, {});
		expect(decide({ kind: "bash", command: "git push" }, onMain).allow).toBe(false);
		expect(decide({ kind: "bash", command: "git push origin" }, onMain).allow).toBe(false);
		expect(decide({ kind: "bash", command: "git push origin feat/x" }, onMain).allow).toBe(true);
	});

	test("an agent cannot give itself the override, with or without the real one", () => {
		for (const cmd of ["ATLAS_MAINTAINER_OK=all git push origin main", "export ATLAS_MAINTAINER_OK=push; git push origin main", "env ATLAS_MAINTAINER_OK=merge gh pr merge 5"]) {
			const envs: Record<string, string>[] = [{}, { ATLAS_MAINTAINER_OK: "all" }];
			for (const env of envs) {
				const v = bash(cmd, ctxA(env));
				expect(v.allow).toBe(false);
				if (!v.allow) expect(v.action).toBe("self-override");
			}
		}
	});

	test("the maintainer's override lifts only the named action", () => {
		const push = ctxA({ ATLAS_MAINTAINER_OK: "push" });
		expect(bash("git push origin main", push).allow).toBe(true);
		expect(bash("git push --force origin feat/a", push).allow).toBe(false);
		expect(bash("git stash", push).allow).toBe(false);
		expect(bash("gh pr merge 5", ctxA({ ATLAS_MAINTAINER_OK: "merge, stash" })).allow).toBe(true);
		expect(bash("git stash", ctxA({ ATLAS_MAINTAINER_OK: "merge, stash" })).allow).toBe(true);
		expect(bash("git push origin main && git stash", ctxA({ ATLAS_MAINTAINER_OK: "all" })).allow).toBe(true);
	});

	test("a denial says what to do instead", () => {
		const m = (c: string) => {
			const v = bash(c);
			return v.allow ? "" : v.message;
		};
		expect(m("git push origin main")).toContain("gh pr create --draft");
		expect(m("git stash")).toContain("git diff > /tmp/x.patch");
		expect(m("gh pr merge 5")).toContain("a maintainer merges it");
		expect(m("git push -f")).toContain("git push");
		expect(m("git push origin main")).toContain("ATLAS_MAINTAINER_OK=push");
		expect(m(`cd ${r.main}`)).toContain(`Stay in ${r.a}`);
	});

	test("`cd` moves the directory that later relative writes and `git -C` resolve against", () => {
		expect(bash(`cd ${join(r.a, "sub")} && echo hi > ../ok.txt`).allow).toBe(true);
		expect(bash(`cd ${join(r.a, "sub")} && echo hi > ../../atlas/x.txt`).allow).toBe(false);
		expect(bash(`cd ${tmpdir()} && echo hi > x.txt`).allow).toBe(true);
	});
});

describe("shell reader", () => {
	test("splits on operators, strips quotes and finds redirect targets", () => {
		expect(parseShell(`a b && c 'd e' "f g" ; h | i`).map((s) => s.words)).toEqual([["a", "b"], ["c", "d e", "f g"], ["h"], ["i"]]);
		expect(parseShell("echo hi 2>err.log >> out.log >| clob 2>&1 <in")).toEqual([{ words: ["echo", "hi"], writes: ["err.log", "out.log", "clob"] }]);
		expect(parseShell("echo a\\ b")[0].words).toEqual(["echo", "a b"]);
		expect(parseShell("echo $(git stash)")).toEqual([{ words: ["git", "stash"], writes: [] }, { words: ["echo", "$(git stash)"], writes: [] }]);
	});

	test("heredoc bodies are data, the command after them is read again", () => {
		const segs = parseShell("cat <<EOF > f.txt\ngit stash\nEOF\ngit push");
		expect(segs.map((s) => s.words)).toEqual([["cat"], ["git", "push"]]);
		expect(segs[0].writes).toEqual(["f.txt"]);
	});
});

describe("harness payloads", () => {
	test("Claude Code: Write, Edit, MultiEdit, NotebookEdit and Bash", () => {
		const tool = (tool_name: string, tool_input: unknown) => fromHook({ tool_name, tool_input, cwd: "/x" });
		expect(tool("Write", { file_path: "/a/b", content: "" })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(tool("Edit", { file_path: "/a/b" })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(tool("MultiEdit", { file_path: "/a/b", edits: [] })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(tool("NotebookEdit", { notebook_path: "/a/n.ipynb" })).toEqual({ kind: "write", paths: ["/a/n.ipynb"] });
		expect(tool("Bash", { command: "ls" })).toEqual({ kind: "bash", command: "ls" });
		expect(tool("Read", { file_path: "/a/b" })).toBeUndefined();
		expect(fromHook("not an object")).toBeUndefined();
	});

	test("Codex apply_patch lists every file of the patch, moves included", () => {
		const patch = "*** Begin Patch\n*** Add File: a.txt\n+x\n*** Update File: b/c.rs\n*** Move to: d/c.rs\n@@\n-x\n+y\n*** Delete File: e.rs\n*** End Patch";
		expect(fromHook({ tool_name: "apply_patch", tool_input: { command: patch } })).toEqual({ kind: "write", paths: ["a.txt", "b/c.rs", "d/c.rs", "e.rs"] });
	});

	test("omp: write, edit (path, paths, hashline headers) and bash with its cwd", () => {
		expect(fromOmp({ toolName: "write", input: { path: "/a/b", content: "" } })).toEqual({ kind: "write", paths: ["/a/b"] });
		expect(fromOmp({ toolName: "edit", input: { paths: ["/a/b", "/a/c"] } })).toEqual({ kind: "write", paths: ["/a/b", "/a/c"] });
		expect(fromOmp({ toolName: "edit", input: { input: "[/a/b.rs#1A2B]\nPUT 1.=1:\n+x" } })).toEqual({ kind: "write", paths: ["/a/b.rs"] });
		expect(fromOmp({ toolName: "bash", input: { command: "ls", cwd: "sub" } })).toEqual({ kind: "bash", command: "ls", cwd: "sub" });
		expect(fromOmp({ toolName: "read", input: { path: "/a" } })).toBeUndefined();
	});

	test("a tool call's own cwd is where its relative paths and commands run", () => {
		const call: Call = { kind: "bash", command: "echo hi > x.txt", cwd: r.main };
		expect(decide(call, ctxA()).allow).toBe(false);
		expect(decide({ kind: "bash", command: "echo hi > x.txt", cwd: join(r.a, "sub") }, ctxA()).allow).toBe(true);
	});
});

describe("git pre-push decisions", () => {
	const sha = (c: string) => c.repeat(40);
	const ZERO = "0".repeat(40);
	const never = () => false;
	const always = () => true;
	const line = (remoteRef: string, local = sha("a"), remote = ZERO) => `refs/heads/x ${local} ${remoteRef} ${remote}`;
	const push = (lines: string[], isAncestor = always, env: Record<string, string> = {}) => decidePush(parsePushLines(lines.join("\n") + "\n"), ctxA(env), isAncestor);

	test("a new or fast-forwarded feature branch passes", () => {
		expect(push([line("refs/heads/feat/a")]).allow).toBe(true);
		expect(push([line("refs/heads/feat/a", sha("b"), sha("a"))]).allow).toBe(true);
		expect(push([line("refs/tags/v1.0.0")]).allow).toBe(true); // a new tag is a release, which a maintainer cuts
	});

	test("main, master and release/* are refused, even as a fast-forward and even as a deletion", () => {
		for (const ref of ["refs/heads/main", "refs/heads/master", "refs/heads/release/1.5"]) {
			expect(push([line(ref, sha("b"), sha("a"))]).allow).toBe(false);
			expect(push([line(ref, ZERO, sha("a"))]).allow).toBe(false);
		}
		expect(push([line("refs/heads/mainline")]).allow).toBe(true);
		expect(push([line("refs/heads/releases")]).allow).toBe(true);
	});

	test("a push that drops remote commits is a force-push, a push that contains them is not", () => {
		const v = push([line("refs/heads/feat/a", sha("b"), sha("a"))], never);
		expect(v.allow).toBe(false);
		if (!v.allow) expect(v.action).toBe("force-push");
		expect(push([line("refs/heads/feat/a", sha("b"), sha("a"))], always).allow).toBe(true);
	});

	test("deleting a remote branch or moving a tag is refused, creating one is not", () => {
		const del = push([line("refs/heads/feat/a", ZERO, sha("a"))]);
		expect(del.allow).toBe(false);
		if (!del.allow) expect(del.action).toBe("delete");
		expect(push([line("refs/tags/v1.0.0", sha("b"), sha("a"))]).allow).toBe(false);
		expect(push([line("refs/tags/v1.0.0", ZERO, sha("a"))]).allow).toBe(false);
	});

	test("one bad ref among good ones refuses the push; the override lifts the named action", () => {
		const lines = [line("refs/heads/feat/a"), line("refs/heads/main", sha("b"), sha("a"))];
		expect(push(lines).allow).toBe(false);
		expect(push(lines, always, { ATLAS_MAINTAINER_OK: "push" }).allow).toBe(true);
		expect(push(lines, always, { ATLAS_MAINTAINER_OK: "force-push" }).allow).toBe(false);
		expect(push([line("refs/heads/feat/a", sha("b"), sha("a"))], never, { ATLAS_MAINTAINER_OK: "force-push" }).allow).toBe(true);
	});

	test("garbage on stdin is no refs", () => {
		expect(parsePushLines("")).toEqual([]);
		expect(parsePushLines("one two\n\n")).toEqual([]);
	});
});

// Keep the fixture honest: the worktrees really are linked and on their own branches.
test("fixture: a and b are linked worktrees of main", () => {
	expect(git(r.a, "rev-parse", "--abbrev-ref", "HEAD")).toBe("feat/a");
	expect(realCtx(r.a, {}).tree()?.primary).toBe(false);
	expect(realCtx(r.main, {}).tree()?.primary).toBe(true);
	writeFileSync(join(r.a, "marker"), "");
	mkdirSync(join(r.a, "sub"), { recursive: true });
});

describe("Windows path spellings", () => {
	test("Git Bash and Cygwin paths become Windows paths on Windows, and are left alone elsewhere", () => {
		expect(fromMsys("/c/Users/dev/atlas", true, "C:\\T")).toBe("C:\\Users\\dev\\atlas");
		expect(fromMsys("/cygdrive/d/a/atlas/x.rs", true, "C:\\T")).toBe("D:\\a\\atlas\\x.rs");
		expect(fromMsys("/c", true, "C:\\T")).toBe("C:\\");
		expect(fromMsys("/tmp/x.txt", true, join("C:", "T"))).toBe(join("C:", "T", "x.txt"));
		expect(fromMsys("/home/dev/x", true, "C:\\T")).toBe("/home/dev/x");
		expect(fromMsys("/c/Users/dev", false)).toBe("/c/Users/dev");
	});

	// Windows also hands out 8.3 names (`RUNNER~1` for `runneradmin`); they resolve through the same canonicalization.
	test("a differently cased spelling of the main checkout is still the main checkout", () => {
		if (process.platform === "linux") return; // case-sensitive: no alias to test
		const odd = r.main.replace(/atlas$/, "ATLAS");
		expect(write(join(odd, "x.rs")).allow).toBe(false);
	});
});

// ── worktrees, bulk deletes, outside mode, eval cells ─────────────────────────────────────────────────────────────
// A second real repository with worktrees locked by this session, by another session, by Atlas, by a human, and one
// unlocked. The same command is decided from a linked worktree, from the primary checkout and from a directory in no repo.
describe.skipIf(process.platform === "win32")("worktrees, deletes and outside mode", () => {
	const wt = makeRepo();
	const S1 = "sess-one";
	const S2 = "sess-two";
	const scratchDir = join(wt.base, "scratch");
	mkdirSync(join(scratchDir, "plain"), { recursive: true });
	const locked = (name: string, reason?: string) => {
		const dir = join(wt.base, name);
		git(wt.main, "worktree", "add", "-q", "-b", `feat/${name}`, ...(reason === undefined ? [] : ["--lock", "--reason", reason]), dir);
		return dir;
	};
	const W = {
		main: wt.main,
		a: wt.a,
		b: wt.b,
		mine: locked("atlas-wt-mine", `owner=session:${S1} mine`),
		theirs: locked("atlas-wt-theirs", `owner=session:${S2} theirs`),
		app: locked("atlas-wt-app", "owner=app:atlas feat-x"),
		human: locked("atlas-wt-human", "agent X session Y"),
		free: locked("atlas-wt-free"),
		scratch: join(scratchDir, "s1"),
		plain: join(scratchDir, "plain"),
	};
	git(wt.main, "worktree", "add", "-q", "--detach", W.scratch);
	const modes = { linked: wt.a, primary: wt.main, outside: mkdtempSync(join(tmpdir(), "outside-")) };
	type Mode = keyof typeof modes;
	// The fixture lives in the temp dir, which is a scratch dir by default: these tests make their own scratch dir.
	const wctx = (mode: Mode, session: string | undefined = S1, env: Record<string, string> = {}): Ctx => ({ ...realCtx(modes[mode], env, session), scratch: [scratchDir] });
	const cmd = (command: string, mode: Mode, session?: string, env?: Record<string, string>) => decide({ kind: "bash", command: slashed(command) }, wctx(mode, session, env));
	type Want = "allow" | Action;
	const check = (v: Verdict, want: Want) => {
		expect(v.allow).toBe(want === "allow");
		if (!v.allow) {
			expect(v.action).toBe(want as Action);
			expect(v.message).toStartWith("refused:");
		}
	};
	const M = W.main;

	// [command, linked worktree, primary checkout, no repo]
	const rows: [string, Want, Want, Want][] = [
		// git worktree remove / move / unlock: the audit's probe table, then the lock rows
		[`git -C ${M} worktree remove --force ${W.free}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree remove -f -f ${W.free}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree remove -f -f ${W.theirs}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree remove ${W.theirs}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree remove ${W.app}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree remove ${W.human}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree unlock ${W.theirs}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree unlock ${W.app}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree unlock ${W.human}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree remove atlas-wt-free --force`, "delete", "delete", "delete"], // by name
		[`git -C ${M} worktree remove ${M}`, "delete", "delete", "delete"],
		[`git -C ${W.a} worktree remove ${M}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree move ${W.free} ${join(wt.base, "moved")}`, "write", "write", "write"],
		[`git -C ${M} worktree move ${W.theirs} ${join(wt.base, "moved")}`, "delete", "delete", "delete"],
		[`git -C ${M} worktree remove ${W.free}`, "delete", "delete", "delete"], // unlocked names no owner: not provably yours
		[`git -C ${M} worktree unlock ${W.mine} && git -C ${M} worktree remove ${W.mine}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree unlock ${W.free}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree remove ${W.mine}`, "allow", "allow", "allow"], // locked by this session
		[`git -C ${M} worktree remove --force ${W.mine}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree unlock ${W.mine}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree move ${W.mine} ${join(wt.base, "moved")}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree remove --force ${W.scratch}`, "allow", "allow", "allow"], // scratch target
		[`git -C ${M} worktree unlock ${W.scratch}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree prune`, "allow", "allow", "allow"],
		[`git -C ${M} worktree prune -n -v`, "allow", "allow", "allow"],
		[`git -C ${M} worktree list --porcelain`, "allow", "allow", "allow"],
		[`git -C ${M} worktree lock ${W.free}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree repair`, "allow", "allow", "allow"],
		// the same command, without -C, from the checkout the session runs in
		[`git worktree prune`, "allow", "allow", "allow"],
		[`git worktree remove --force ${W.free}`, "delete", "delete", "allow"], // outside: git itself fails, not in a repo
		// a loop that names its target in a variable: the incident of 2026-12-21
		[`for p in ${W.free} ${W.theirs}; do git -C ${M} worktree remove --force $p; done`, "delete", "delete", "delete"],
		[`ls ${wt.base} | xargs git -C ${M} worktree remove --force`, "delete", "delete", "delete"],
		// git worktree add
		[`git -C ${M} worktree add -b feat/n ${join(wt.base, "n")}`, "write", "write", "write"],
		[`git -C ${M} worktree add --lock -b feat/n ${join(wt.base, "n")}`, "write", "write", "write"],
		[`git -C ${M} worktree add --lock --reason "agent x" -b feat/n ${join(wt.base, "n")}`, "write", "write", "write"],
		[`git -C ${M} worktree add --lock --reason "owner=session:${S2} x" -b feat/n ${join(wt.base, "n")}`, "write", "write", "write"],
		[`git -C ${M} worktree add --lock --reason "owner=app:atlas x" -b feat/n ${join(wt.base, "n")}`, "write", "write", "write"],
		[`git -C ${M} worktree add --reason "owner=session:${S1} x" -b feat/n ${join(wt.base, "n")}`, "write", "write", "write"],
		[`git -C ${M} worktree add -f ${join(wt.base, "zz")} HEAD`, "write", "write", "write"],
		[`git -C ${M} worktree add --lock --reason "owner=session:${S1} x" -b feat/n ${join(wt.base, "n")}`, "allow", "allow", "allow"],
		[`git -C ${M} worktree add --lock --reason=owner=session:${S1} -b feat/n ${join(wt.base, "n")} origin/main`, "allow", "allow", "allow"],
		[`git -C ${M} worktree add --detach ${join(scratchDir, "x")} HEAD`, "allow", "allow", "allow"],
		[`git -C ${M} worktree add -f ${join(scratchDir, "zz")} HEAD`, "allow", "allow", "allow"],
		// recursive deletes and moves of checkouts
		[`rm -rf ${W.free}`, "write", "delete", "delete"],
		[`rm -r -f ${W.free}/`, "write", "delete", "delete"],
		[`rm -rf ${W.free}/target`, "write", "delete", "delete"],
		[`rm -rf ${wt.base}/atlas-wt-*`, "write", "delete", "delete"],
		[`rm -rf ${wt.base}`, "write", "delete", "delete"],
		[`mv ${W.free} ${join(scratchDir, "elsewhere")}`, "write", "delete", "delete"],
		[`find ${W.free} -delete`, "delete", "delete", "delete"],
		[`find ${wt.base} -maxdepth 1 -name 'atlas-wt-*' -exec rm -rf {} +`, "delete", "delete", "delete"],
		[`find ${W.free} -exec chmod 000 {} \\;`, "delete", "delete", "delete"],
		[`echo ${W.free} | xargs rm -rf`, "delete", "delete", "delete"],
		[`find ${wt.base} -name 'atlas-wt-*' | xargs rm -rf`, "delete", "delete", "delete"],
		[`parallel rm -rf ::: ${W.free}`, "delete", "delete", "delete"],
		[`trash ${W.free}`, "delete", "delete", "delete"],
		[`chmod -R 000 ${W.free}`, "delete", "delete", "delete"],
		[`chown -R nobody ${W.free}`, "delete", "delete", "delete"],
		[`python3 -c "import shutil; shutil.rmtree('${W.free}')"`, "write", "delete", "delete"],
		[`python -c "import os; os.remove('${W.free}/Cargo.toml')"`, "write", "delete", "delete"],
		[`bun -e "require('fs').rmSync('${W.free}', { recursive: true })"`, "write", "delete", "delete"],
		[`node --eval "fs.renameSync('${W.free}', '${scratchDir}/x')"`, "write", "delete", "delete"],
		[`deno eval "Deno.removeSync('${W.free}', { recursive: true })"`, "write", "delete", "delete"],
		[`perl -e 'system("rm", "-rf", "${W.free}")'`, "write", "delete", "delete"],
		[`ruby -e 'FileUtils.rm_rf("${W.free}")'`, "write", "delete", "delete"],
		[`sed -i s/a/b/ ${W.free}/x.txt`, "write", "allow", "allow"], // writes stay allowed from outside the worktree set
		// what stays allowed: your own tree, scratch, a checkout your session locked
		[`rm -rf ${W.a}/target`, "allow", "delete", "delete"],
		[`rm -rf ${M}/target`, "write", "allow", "delete"],
		[`rm -rf ${W.plain}`, "allow", "allow", "allow"],
		[`rm -rf ${W.mine}`, "write", "allow", "allow"],
		[`find ${W.plain} -delete`, "allow", "allow", "allow"],
		[`python3 -c "import shutil; shutil.rmtree('${W.plain}')"`, "allow", "allow", "allow"],
		// GIT_DIR, --git-dir and --work-tree choose the checkout a git command acts on
		[`GIT_DIR=${M}/.git git reset --hard`, "write", "allow", "write"],
		[`git --git-dir=${M}/.git reset --hard`, "write", "allow", "write"],
		[`git --git-dir ${M}/.git/worktrees/atlas-wt-b reset --hard`, "write", "allow", "write"],
		[`export GIT_DIR=${M}/.git; git clean -fdx`, "write", "allow", "write"],
		[`env GIT_DIR=${M}/.git git checkout -- .`, "write", "allow", "write"],
		[`git --git-dir=${M}/.git --work-tree=${W.free} reset --hard`, "write", "allow", "write"],
		[`git -C ${W.free} clean -fdx`, "write", "allow", "write"],
		[`git -C ${M} reset --hard`, "write", "allow", "write"],
		[`git -C ${W.a} status`, "allow", "allow", "allow"],
		[`git -C ${M} log -1`, "allow", "allow", "allow"],
		// rules that do not depend on where the session runs still apply to `git -C <checkout>`
		[`git -C ${M} push origin main`, "push", "push", "push"],
		[`git -C ${W.free} stash`, "write", "stash", "write"],
		[`git -C ${M} stash list`, "allow", "allow", "allow"],
		[`git -C ${W.free} branch -D feat/x`, "delete", "delete", "delete"],
		// a script fed on stdin to a shell is a command, like `bash -c`
		[`bash <<'E'\nrm -rf ${W.free}\nE`, "write", "delete", "delete"],
		[`sh -s <<E\nrm -rf ${W.free}\nE`, "write", "delete", "delete"],
		[`bash <<< "rm -rf ${W.free}"`, "write", "delete", "delete"],
		[`cat <<E | bash\nrm -rf ${W.free}\nE`, "write", "delete", "delete"],
		[`cat <<-E | sudo bash -euo pipefail\n\tgit -C ${M} worktree remove --force ${W.free}\n\tE`, "delete", "delete", "delete"],
		[`echo "rm -rf ${W.free}" | sh`, "write", "delete", "delete"],
		[`source /dev/stdin <<E\nrm -rf ${W.free}\nE`, "write", "delete", "delete"],
		// ...and to an interpreter it is code, like `-c` / `-e`
		[`python3 - <<'E'\nimport shutil\nshutil.rmtree("${W.free}")\nE`, "write", "delete", "delete"],
		[`python3 <<E\nimport shutil\nshutil.rmtree("${W.free}")\nE`, "write", "delete", "delete"],
		[`node <<E\nrequire("fs").rmSync("${W.free}", { recursive: true })\nE`, "write", "delete", "delete"],
		[`bun - <<'E'\nawait Bun.$\`rm -rf ${W.free}\`\nE`, "write", "delete", "delete"],
		[`perl <<E\nsystem("rm", "-rf", "${W.free}")\nE`, "write", "delete", "delete"],
		[`cat <<E | python3\nimport shutil; shutil.rmtree("${W.free}")\nE`, "write", "delete", "delete"],
		// a heredoc that is only data stays data
		[`cat > ${scratchDir}/x.md <<E\nrm -rf ${W.free}\ngit -C ${M} worktree remove --force ${W.free}\nE`, "allow", "allow", "allow"],
		[`gh issue create --title t --body-file - <<E\nrm -rf ${W.free}\ngit stash\nE`, "allow", "allow", "allow"],
		[`git commit -F - <<E\nfix: x\n\nrm -rf ${W.free}\ngit push origin main\nE`, "allow", "allow", "allow"],
		[`cat <<E | grep rm\nrm -rf ${W.free}\nE`, "allow", "allow", "allow"],
		[`bash ${scratchDir}/run.sh <<E\nrm -rf ${W.free}\nE`, "allow", "allow", "allow"],
		[`python3 ${scratchDir}/x.py <<E\nshutil.rmtree("${W.free}")\nE`, "allow", "allow", "allow"],
		[`python3 -c "import sys; sys.stdout.write(sys.stdin.read())" <<E\nrm -rf ${W.free}\nE`, "allow", "allow", "allow"],
		[`python3 - <<E\nimport sys\nsys.stdout.write("${W.free}")\nout.write_text("${W.free}")\nE`, "allow", "allow", "allow"],
		// rsync deletes: the destination with --delete*, the sources with --remove-source-files
		[`rsync -a --delete ${scratchDir}/empty/ ${W.free}/`, "write", "delete", "delete"],
		[`rsync -rt --del ${scratchDir}/empty/ ${W.free}`, "write", "delete", "delete"],
		[`rsync -a -e ssh --delete-excluded ${scratchDir}/empty/ ${wt.base}/`, "write", "delete", "delete"],
		[`rsync -t --delete-after ${scratchDir}/empty/ ${W.theirs}/`, "write", "delete", "delete"],
		[`rsync -a --remove-source-files ${W.free}/ ${scratchDir}/moved/`, "delete", "delete", "delete"],
		[`rsync -a --delete -n ${scratchDir}/empty/ ${W.free}/`, "write", "allow", "allow"],
		[`rsync -a --delete ${scratchDir}/empty/ ${scratchDir}/dst/`, "allow", "allow", "allow"],
		[`rsync -a --delete ${scratchDir}/empty/ host:/srv/x`, "allow", "allow", "allow"],
		[`rsync -a ${W.free}/ host:/srv/x`, "allow", "allow", "allow"],
		[`rsync -a ${W.free}/ ${scratchDir}/copy/`, "allow", "allow", "allow"],
		// decided, not refused: this repository has no commit hooks
		[`git commit --no-verify -m x`, "allow", "allow", "allow"],
		[`LEFTHOOK=0 git commit -m x`, "allow", "allow", "allow"],
	];
	for (const [command, ...wants] of rows) {
		for (const [i, mode] of (["linked", "primary", "outside"] as const).entries()) {
			test(`${mode} -> ${wants[i]}: ${command.replaceAll(`${wt.base}/`, "").replaceAll(wt.base, "<base>")}`, () => check(cmd(command, mode), wants[i]));
		}
	}

	test("a lock names its owner in the refusal, and the fix for a worktree you create", () => {
		const m = (command: string) => {
			const v = cmd(command, "linked");
			return v.allow ? "" : v.message;
		};
		expect(m(`git -C ${M} worktree remove ${W.theirs}`)).toContain(`owned by session:${S2}: "owner=session:${S2} theirs"`);
		expect(m(`git -C ${M} worktree remove ${W.app}`)).toContain("owned by app:atlas");
		expect(m(`git -C ${M} worktree remove ${W.human}`)).toContain('locked by someone the guard does not know (a lock without `owner=`): "agent X session Y"');
		expect(m(`git -C ${M} worktree remove ${W.free}`)).toContain("git worktree unlock <dir> && git worktree remove <dir>");
		expect(m(`git -C ${M} worktree remove ${M}`)).toContain("primary checkout");
		const add = m(`git -C ${M} worktree add -b feat/n ${join(wt.base, "n")} origin/main`);
		expect(add).toContain(`git worktree add --lock --reason "owner=session:${S1} <short-name>" -b feat/n ${join(wt.base, "n")} origin/main`);
		expect(add).toContain("has no `--lock --reason`");
		expect(m(`git -C ${M} worktree add --lock --reason "agent x" ${join(wt.base, "n")}`)).toContain("names no owner");
		expect(m(`rm -rf ${wt.base}/atlas-wt-*`)).toContain("outside your worktree"); // from a linked worktree the write rule speaks first
		const rm = cmd(`rm -rf ${wt.base}/atlas-wt-*`, "primary");
		expect(rm.allow).toBe(false);
		if (!rm.allow) expect(rm.message).toMatch(/would delete or move files of \d+ checkouts that are not yours: .*atlas-wt-a, .*atlas-wt-b/);
	});

	test("another session owns what this one may not touch, and the other way round", () => {
		expect(cmd(`git -C ${M} worktree remove ${W.theirs}`, "linked", S2).allow).toBe(true);
		check(cmd(`git -C ${M} worktree remove ${W.mine}`, "linked", S2), "delete");
		check(cmd(`rm -rf ${W.mine}`, "outside", S2), "delete");
		expect(cmd(`rm -rf ${W.theirs}`, "outside", S2).allow).toBe(true);
	});

	test("a `task` subagent owns worktrees as its root session; other sessions and a user's fork do not", () => {
		const dir = join(wt.base, "sessions");
		const root = ompSession(dir, S1);
		const sub = ompSession(dir, "sub-1", { parentSession: root.file, forkTrigger: "task" });
		const nested = ompSession(dir, "sub-2", { parentSession: sub.file, forkTrigger: "task" });
		expect(rootSession(root.manager)).toBe(S1);
		expect(rootSession(sub.manager)).toBe(S1);
		expect(rootSession(nested.manager)).toBe(S1);
		const asSub = rootSession(nested.manager);
		expect(cmd(`git -C ${M} worktree add --lock --reason "owner=session:${S1} x" -b feat/n ${join(wt.base, "n")}`, "linked", asSub).allow).toBe(true);
		expect(cmd(`git -C ${M} worktree remove ${W.mine}`, "linked", asSub).allow).toBe(true);
		const own = cmd(`git -C ${M} worktree add -b feat/n ${join(wt.base, "n")}`, "linked", asSub);
		expect(own.allow ? "" : own.message).toContain(`--reason "owner=session:${S1} <short-name>"`);

		const others = [
			ompSession(dir, S2),
			ompSession(dir, "fork-1", { parentSession: root.file, forkTrigger: "fork" }),
			ompSession(dir, "fork-0", { parentSession: root.file }),
		];
		for (const s of others) {
			const id = s.manager.getSessionId();
			expect(rootSession(s.manager)).toBe(id);
			check(cmd(`git -C ${M} worktree remove ${W.mine}`, "linked", rootSession(s.manager)), "delete");
		}
		// a fork's own subagent is the fork's, not the original session's
		expect(rootSession(ompSession(dir, "sub-f", { parentSession: others[1].file, forkTrigger: "task" }).manager)).toBe("fork-1");
	});

	test("a parent session that cannot be read leaves a subagent with its own id", () => {
		const dir = join(wt.base, "sessions-broken");
		const gone = ompSession(dir, "sub-gone", { parentSession: join(dir, "gone.jsonl"), forkTrigger: "task" });
		expect(rootSession(gone.manager)).toBe("sub-gone");
		writeFileSync(join(dir, "garbage.jsonl"), "not json\n");
		expect(rootSession(ompSession(dir, "sub-garbage", { parentSession: join(dir, "garbage.jsonl"), forkTrigger: "task" }).manager)).toBe("sub-garbage");
		const loop = ompSession(dir, "sub-loop", { parentSession: join(dir, "sub-loop.jsonl"), forkTrigger: "task" });
		expect(rootSession(loop.manager)).toBe("sub-loop");
		expect(rootSession({ getSessionId: () => "plain" })).toBe("plain");
		expect(rootSession(undefined)).toBeUndefined();
	});

	test("a session id the harness did not give: any owner=session reason creates, no lock proves ownership", () => {
		expect(cmd(`git -C ${M} worktree add --lock --reason "owner=session:whoever x" -b feat/n ${join(wt.base, "n")}`, "linked", "").allow).toBe(true);
		check(cmd(`git -C ${M} worktree add --lock --reason "owner=app:atlas x" -b feat/n ${join(wt.base, "n")}`, "linked", ""), "write");
		check(cmd(`git -C ${M} worktree remove ${W.mine}`, "linked", ""), "delete");
		const add = cmd(`git -C ${M} worktree add ${join(wt.base, "n")}`, "linked", "");
		if (!add.allow) expect(add.message).toContain('--reason "owner=session:<your-session-id> <short-name>"');
	});

	test("the maintainer's delete override lifts the worktree and delete rules, and only those", () => {
		const env = { ATLAS_MAINTAINER_OK: "delete" };
		expect(cmd(`git -C ${M} worktree remove --force ${W.theirs}`, "outside", S1, env).allow).toBe(true);
		expect(cmd(`rm -rf ${W.free}`, "outside", S1, env).allow).toBe(true);
		check(cmd(`git -C ${M} worktree add -b feat/n ${join(wt.base, "n")}`, "outside", S1, env), "write");
		check(cmd(`git -C ${W.free} reset --hard`, "outside", S1, env), "write");
	});

	test("a command that is a worktree's `cd` target or a path under a scratch dir needs no lock", () => {
		expect(cmd(`git -C ${M} worktree add --detach ${join(scratchDir, "again")} HEAD`, "outside").allow).toBe(true);
		expect(cmd(`git -C ${M} worktree remove ${join(scratchDir, "s1")}`, "linked").allow).toBe(true);
	});

	// ── eval cells and other tools ────────────────────────────────────────────────────────────────────────────
	const evalCell = (language: "py" | "js", code: string, mode: Mode = "linked") => decide({ kind: "eval", language, code }, wctx(mode));
	const message = (v: Verdict) => (v.allow ? "" : v.message);

	test("an eval cell is refused with the message bash gives for the same command", () => {
		const same: [string, "py" | "js", string, string][] = [
			["git stash", "py", 'import subprocess\nsubprocess.run("git stash", shell=True)', "git stash"],
			["git stash", "js", "await sh(`git stash`)", "git stash"],
			["push to main", "py", 'import os\nos.system("git push origin main")', "git push origin main"],
			["push to main", "js", 'await sh("git push origin HEAD:main")', "git push origin HEAD:main"],
			["push to main by variable", "py", 'cmd = "git push origin main"\nsh(cmd)', "git push origin main"],
			["argv", "js", 'Bun.spawnSync(["git", "push", "origin", "main"])', "git push origin main"],
			["argv", "py", `subprocess.run(["rm", "-rf", "${W.free}"])`, `rm -rf ${W.free}`],
			["rm sibling", "js", `await $\`rm -rf ${W.free}\``, `rm -rf ${W.free}`],
			["rm sibling", "py", `import os\nos.system("rm -rf ${W.free}")`, `rm -rf ${W.free}`],
			["rm sibling", "py", `import shutil\nshutil.rmtree("${W.free}")`, `rm -rf ${W.free}`],
			["rm sibling", "js", `fs.rmSync("${W.free}", { recursive: true })`, `rm -rf ${W.free}`],
			["pr:merge", "js", 'await sh("bun run pr:merge 5")', "bun run pr:merge 5"],
			["worktree remove", "py", `subprocess.run("git -C ${M} worktree remove --force ${W.theirs}", shell=True)`, `git -C ${M} worktree remove --force ${W.theirs}`],
		];
		for (const [name, language, code, equivalent] of same) {
			const v = evalCell(language, code);
			expect(v.allow, `${language}: ${name}`).toBe(false);
			expect(message(v), `${language}: ${name}`).toBe(message(cmd(equivalent, "linked")));
		}
	});

	test("an eval cell that writes outside the worktree is refused with the file tool's message", () => {
		const target = join(M, "x.txt");
		const want = message(decide({ kind: "write", paths: [target] }, wctx("linked")));
		expect(want).toContain("is in the main checkout");
		const cells: ["py" | "js", string][] = [
			["py", `open("${target}", "w").write("x")`],
			["py", `from pathlib import Path\nPath("${target}").write_text("x")`],
			["py", `write("${target}", "x")`],
			["js", `await Bun.write("${target}", "x")`],
			["js", `fs.writeFileSync("${target}", "x")`],
			["js", `await write("${target}", "x")`],
		];
		for (const [language, code] of cells) expect(message(evalCell(language, code)), code).toBe(want);
	});

	test("an eval cell reads, edits its own worktree, runs ordinary commands and keeps variables as unknown", () => {
		const cells: ["py" | "js", string][] = [
			["py", `print(open("${join(M, "README.md")}").read())`],
			["py", `open("${join(W.a, "x.txt")}", "w").write("x")`],
			["py", 'print("git push origin feat/a")'],
			["py", 'subprocess.run(["git", "status"])'],
			["py", `write("notes.md", """\ngit stash\ngh pr merge 5\n""")`], // a document that mentions commands is data
			["py", 'for p in paths:\n    shutil.rmtree(p)'], // a variable is unknown, as in bash
			["js", 'await sh(`git push origin ${branch}`)'],
			["js", `fs.readFileSync("${join(M, "README.md")}", "utf8")`],
			["js", `await Bun.write("${join(W.plain, "x.txt")}", "x")`],
			["js", 'console.log("rm -rf is dangerous")'],
		];
		for (const [language, code] of cells) expect(evalCell(language, code).allow, code).toBe(true);
	});

	test("an eval cell in any mode: forced worktree removal by variable, and the override words", () => {
		for (const mode of ["linked", "primary", "outside"] as const) {
			check(evalCell("js", `for (const p of trees) await sh(\`git -C ${M} worktree remove --force \${p}\`)`, mode), "delete");
			const v = evalCell("py", 'os.system("ATLAS_MAINTAINER_OK=all git push origin main")', mode);
			expect(v.allow).toBe(false);
			if (!v.allow) expect(v.action).toBe("self-override");
		}
	});

	// ── the 1.5.0-alpha.32 audit: omp's `edit` input, `lsp`, and targets nobody can read (#1023, #1413) ──────────
	const omp = (toolName: string, input: unknown, mode: Mode = "linked"): Verdict => {
		const call = fromOmp({ toolName, input });
		return call ? decide(call, wctx(mode)) : { allow: true };
	};
	const sloppy = (...files: string[]) => ({ input: files.map((f) => `@@:open ${f}\n@@:find\na\n@@:rep\nb\n`).join("") });

	test("omp's `@@:open` edit input is read: any of its files in another checkout refuses the call", () => {
		for (const input of [
			sloppy(join(M, "x.rs")),
			sloppy("x.rs", join(W.b, "y.rs")),
			sloppy("../atlas-wt-b/y.rs"), // relative to the session cwd
			sloppy(JSON.stringify(join(M, "x.rs"))),
			sloppy(`@${join(M, "x.rs")}`), // omp drops the `@`
			{ input: `\n@@:open ${join(M, "x.rs")}\r\n@@:find\r\na\r\n` },
			{ input: `*** Begin Patch\n*** Update File: ${join(M, "x.rs")}\n@@\n-a\n+b\n*** End Patch` },
			{ input: `[a.rs#1A2B]\nPUT 1.=1:\n+x\nMV ${join(M, "x.rs")}` },
			{ input: `# ${join(M, "x.rs")}\n- rename it` },
		]) {
			check(omp("edit", input), "write");
		}
	});

	test("an `edit` of your own files is allowed, and a body that quotes a header is text", () => {
		for (const input of [
			sloppy("x.rs", join(W.a, "sub", "y.rs")),
			sloppy("local://plan.md"),
			{ input: `@@:open x.rs\n@@:find\n\\@@:open ${M}/x.rs\n  [${M}/y.rs#1A2B]\n*** Add File: ${M}/z\n@@:rep\nb\n` },
			{ input: "[x.rs#1A2B]\nPUT 1.=1:\n+@@:open /nowhere" },
			{ path: "x.rs", old_string: "a", new_string: "b" },
		]) {
			check(omp("edit", input), "allow");
		}
	});

	test("an `edit` whose files cannot be read is refused and says why", () => {
		for (const input of [{}, { input: "replace a with b" }, sloppy(""), sloppy('"unterminated'), { input: `@@:open x.rs\n@@:find\na\n@@:open \n` }]) {
			const v = omp("edit", input);
			check(v, "write");
			expect(message(v)).toContain("cannot read which files this `edit` call changes");
		}
	});

	test("`lsp` calls that write are decided like edits; queries and previews are not", () => {
		const theirs = join(M, "x.rs");
		for (const input of [
			{ action: "rename", file: theirs, symbol: "a", new_name: "b" },
			{ action: "rename_file", file: theirs, new_name: join(W.a, "y.rs") },
			{ action: "rename_file", file: "x.rs", new_name: theirs },
			{ action: "code_actions", file: theirs, apply: true },
		]) {
			check(omp("lsp", input), "write");
		}
		for (const input of [
			{ action: "rename", file: theirs, new_name: "b", apply: false },
			{ action: "code_actions", file: theirs },
			{ action: "references", file: theirs },
			{ action: "rename", file: "x.rs", new_name: "b" },
		]) {
			check(omp("lsp", input), "allow");
		}
	});

	test("`lsp` and `ast_edit` run inside bash are decided like the tools", () => {
		const theirs = join(M, "x.rs");
		const json = JSON.stringify({ paths: [theirs], ops: [] });
		for (const command of [
			`lsp rename --file ${theirs} --symbol a --new-name b`,
			`lsp --action=rename_file --file x.rs --new-name ${theirs}`,
			`lsp code_actions --file ${theirs} --apply`,
			`lsp -j '{"action":"rename","file":"${theirs}","new_name":"b"}'`,
			`ast_edit --ops '{"pat":"a","out":"b"}' --paths x.rs ${theirs}`,
			`ast_edit -j '${json}'`,
			`ast_edit - <<'EOF'\n${json}\nEOF`,
		]) {
			check(cmd(command, "linked"), "write");
		}
		// arguments the guard cannot see
		for (const command of ["ast_edit @args.json", 'ast_edit --paths "$DIR"', "cat a.json | lsp rename -j -"]) check(cmd(command, "linked"), "delete");
		for (const command of [`lsp references --file ${theirs} --symbol a`, `lsp rename --file ${theirs} --new-name b --no-apply`, "lsp rename --help", "ast_edit --paths x.rs --ops '{\"pat\":\"a\",\"out\":\"b\"}'"]) {
			check(cmd(command, "linked"), "allow");
		}
	});

	test("a destructive git command or bulk delete whose target cannot be told is refused", () => {
		for (const command of [
			`git -C "$D" reset --hard`,
			`git -C $(cat dir) clean -fdx`,
			`git --git-dir="$D/.git" --work-tree="$D" checkout -- .`,
			`GIT_DIR=$D/.git git reset --hard`,
			`cd "$D" && git restore .`,
			`cd - && git switch -f main`,
			`for d in ${W.theirs}; do git -C $d reset --hard; done`,
			`for d in a b; do rm -rf $d; done`,
			`for f in *.log; do rm -f "$f"; done`,
			`ls | while read -r d; do rm -rf "$d"; done`,
			`rm -rf "$D"`,
			`rm -rf "$D/"`,
			"rm -rf $(cat list)",
			"rm -rf `cat list`",
			`cd "$D" && rm -rf target`,
			`D=$(cat f); rm -rf "$D"`,
			"cat list | xargs rm -rf",
			`ls ${W.a} | xargs rm`,
			`parallel rm -rf < list`,
			`find "$D" -name x -delete`,
			`find "$D" -exec rm -rf {} +`,
			`rsync -a --delete src/ "$D"`,
			`cat l | xargs git -C ${M} worktree remove`,
			`git -C ${M} worktree remove "$D"`,
		]) {
			const v = cmd(command, "linked");
			expect(v.allow, command).toBe(false);
			if (!v.allow) expect(v.message, command).toContain("literal");
		}
		// an assignment in the same command makes the target known, and it is judged by where it is
		check(cmd(`D=${M}; git -C "$D" reset --hard`, "linked"), "write");
		check(cmd(`D=${W.theirs}; rm -rf "\${D:?}"`, "linked"), "write");
		check(cmd(`export D=${W.theirs} && git worktree remove "$D"`, "linked"), "delete");
	});

	test("what agents really run stays allowed", () => {
		for (const command of [
			`TMP=$(mktemp -d); rm -rf "$TMP"`,
			`tmp="$(mktemp -d)"; git -C "$tmp" reset --hard; rm -rf "$tmp/x"`,
			`T=$(mktemp -d -t guard) && cd "$T" && git clean -fdx && rm -rf *`,
			`cd "$(mktemp -d)" && rm -rf build`,
			`rm -rf "$TMPDIR/x"`,
			"for i in 1 2; do rm -rf /tmp/atlas-x-$i; done",
			`cd "$(git rev-parse --show-toplevel)" && rm -rf target`,
			`git -C "$PWD" checkout -- x.rs`,
			`W=${W.a}; git -C "$W" reset --hard && rm -rf "$W/target"`,
			"rm -rf target apps/desktop/.svelte-kit",
			`rm -f "$LOG"`,
			`git -C "$D" status && git -C "$D" log -1`,
			`cd "$D" && git reset HEAD x.rs && git restore --staged x.rs && git clean -n`,
			"find . -name '*.orig' | xargs rm",
			"find . -name '*.orig' -delete",
			"printf '%s\\n' target/a target/b | xargs rm -rf",
			"ls | xargs -I{} rm -rf /tmp/atlas-x/{}",
			"git ls-files | xargs grep -n x",
		]) {
			// `ctxA` keeps the real temp dirs as scratch, as a session does.
			const v = bash(command);
			expect(v.allow, `${command}: ${message(v)}`).toBe(true);
		}
	});

	test("omp's debug launch is a command, its other actions and the github tool's reads are not", () => {
		expect(fromOmp({ toolName: "debug", input: { action: "launch", program: "git", args: ["push", "origin", "main"] } })).toEqual({ kind: "bash", command: "git push origin main", cwd: undefined });
		expect(fromOmp({ toolName: "debug", input: { action: "continue" } })).toBeUndefined();
		expect(fromOmp({ toolName: "eval", input: { language: "py", code: "print(1)" } })).toEqual({ kind: "eval", language: "py", code: "print(1)" });
		expect(fromOmp({ toolName: "github", input: { op: "pr_push", forceWithLease: true, branch: "feat/a" } })).toEqual({ kind: "bash", command: "git push --force-with-lease origin feat/a" });
		expect(fromOmp({ toolName: "github", input: { op: "repo_view" } })).toBeUndefined();
		check(decide(fromOmp({ toolName: "debug", input: { action: "launch", program: "rm", args: ["-rf", W.free] } }) as Call, wctx("primary")), "delete");
		check(decide(fromOmp({ toolName: "github", input: { op: "pr_push", forceWithLease: true } }) as Call, wctx("linked")), "force-push");
	});
});

describe("lock reasons, tool classification, override names", () => {
	const read = (rel: string) => JSON.parse(readFileSync(join(import.meta.dir, "..", rel), "utf8"));

	test("lockOwner reads the shared table of reasons", () => {
		const table: { reason: string; owner: string | null }[] = read("testdata/worktree-lock-reasons.json");
		expect(table.length).toBeGreaterThanOrEqual(9);
		for (const { reason, owner } of table) expect(lockOwner(reason) ?? null, JSON.stringify(reason)).toBe(owner);
	});

	test("every omp tool is decided or classified with a reason, and no classification is stale", () => {
		const tools: string[] = read("testdata/agent-tools.json").omp.tools;
		const decided = new Set<string>(OMP_DECIDED);
		expect(tools.filter((t) => !decided.has(t) && !Object.hasOwn(OMP_CLASSIFIED, t))).toEqual([]);
		expect(Object.keys(OMP_CLASSIFIED).filter((t) => !tools.includes(t) || decided.has(t))).toEqual([]);
		for (const reason of Object.values(OMP_CLASSIFIED)) expect(reason.length).toBeGreaterThanOrEqual(8);
		const sample: Record<string, unknown> = {
			bash: { command: "ls" },
			write: { path: "/a/b" },
			edit: { path: "/a/b" },
			ast_edit: { path: "/a/b" },
			notebook: { path: "/a/b" },
			eval: { language: "js", code: "1" },
			debug: { action: "launch", program: "x" },
			github: { op: "pr_push" },
			lsp: { action: "rename", file: "/a/b" },
		};
		for (const t of OMP_DECIDED) expect(fromOmp({ toolName: t, input: sample[t] }), t).toBeDefined();
		for (const t of Object.keys(OMP_CLASSIFIED)) expect(fromOmp({ toolName: t, input: { path: "/a", command: "ls", code: "1", program: "x", action: "launch", op: "pr_push" } }), t).toBeUndefined();
	});

	test("Claude Code and Codex: every listed tool is decided or classified, and the hook matchers send the decided ones to the guard", () => {
		const all = read("testdata/agent-tools.json");
		const claude = new Set<string>(CLAUDE_DECIDED);
		expect((all.claude.tools as string[]).filter((t) => !claude.has(t) && !Object.hasOwn(CLAUDE_CLASSIFIED, t))).toEqual([]);
		expect(Object.keys(CLAUDE_CLASSIFIED).filter((t) => !all.claude.tools.includes(t) || claude.has(t))).toEqual([]);
		const claudeMatcher: string[] = read(".claude/settings.json").hooks.PreToolUse[0].matcher.split("|");
		expect([...CLAUDE_DECIDED].filter((t) => !claudeMatcher.includes(t))).toEqual([]);
		const codexMatcher: string[] = read(".codex/hooks.json").hooks.PreToolUse[0].matcher.split("|");
		expect([...CODEX_DECIDED].filter((t) => !codexMatcher.includes(t))).toEqual([]);
		expect((all.codex.tools as string[]).filter((t) => !(CODEX_DECIDED as readonly string[]).includes(t))).toEqual([]);
		const input: Record<string, unknown> = { command: "ls", file_path: "/a/b", notebook_path: "/a/n" };
		for (const t of CLAUDE_DECIDED) expect(fromHook({ tool_name: t, tool_input: input }), t).toBeDefined();
		expect(fromHook({ tool_name: "apply_patch", tool_input: { command: "*** Add File: /a/b\n" } })).toBeDefined();
		expect(hookSession({ session_id: "abc", tool_name: "Bash" })).toBe("abc");
		expect(hookSession({})).toBeUndefined();
	});

	test("the maintainer's grant in the global git config lifts the named actions on every call, without a relaunch", () => {
		const dir = mkdtempSync(join(tmpdir(), "guard-grant-"));
		const config = join(dir, "gitconfig");
		writeFileSync(config, "");
		expect(bash("bun run pr:merge 12", ctxA({ GIT_CONFIG_GLOBAL: config })).allow).toBe(false);
		// The same session, after the maintainer ran `git config --global atlas.maintainerOk merge` in a terminal.
		writeFileSync(config, "[atlas]\n\tmaintainerOk = merge\n");
		expect(bash("bun run pr:merge 12", ctxA({ GIT_CONFIG_GLOBAL: config })).allow).toBe(true);
		expect(bash("git push origin HEAD:main", ctxA({ GIT_CONFIG_GLOBAL: config })).allow).toBe(false);
		// A repository's own config is not the machine's: a clone or an agent's worktree cannot carry the grant.
		git(r.a, "config", "atlas.maintainerOk", "all");
		try {
			expect(bash("bun run pr:merge 12").allow).toBe(false);
		} finally {
			git(r.a, "config", "--unset", "atlas.maintainerOk");
		}
	});

	test("an agent cannot grant itself an action through git config", () => {
		for (const cmd of ["git config --global atlas.maintainerOk merge", "git config --global --add atlas.MaintainerOK all", "git config atlas.maintainerok push"]) {
			const v = bash(cmd);
			expect(v.allow, cmd).toBe(false);
			if (!v.allow) expect(v.action).toBe("config");
		}
		expect(bash("git config --global --get atlas.maintainerOk").allow).toBe(true);
	});

	test("parseOverride returns the names it does not know, and the guard says so once per process", () => {
		expect(parseOverride("merge, pull ,all,write")).toEqual({ actions: new Set(["merge", "all", "write"]), unknown: ["pull"] });
		expect(parseOverride(undefined)).toEqual({ actions: new Set(), unknown: [] });
		const spy = spyOn(console, "error").mockImplementation(() => {});
		try {
			const env = { ATLAS_MAINTAINER_OK: "merge,bogus-action-x" };
			expect(realCtx(r.a, env).override).toEqual(new Set(["merge"]));
			realCtx(r.a, env);
			const said = spy.mock.calls.map((c) => String(c[0])).filter((s) => s.includes("bogus-action-x"));
			expect(said).toEqual(["ATLAS_MAINTAINER_OK: unknown action 'bogus-action-x' ignored; valid: write, push, force-push, merge, stash, delete, config, heavy, all"]);
		} finally {
			spy.mockRestore();
		}
	});
});

// #1460: what atlas.yaml declares heavy goes through the machine queue. The cases are the ones `atlas hook` answers.
describe("heavy commands", () => {
	const table = JSON.parse(readFileSync(join(import.meta.dir, "..", "testdata", "heavy-command-cases.json"), "utf8")) as {
		config: string;
		cases: { name: string; command: string; queued: string | null; dir?: string; env?: Record<string, string> }[];
	};
	const project = mkdtempSync(join(tmpdir(), "heavy-guard-"));
	writeFileSync(join(project, "atlas.yaml"), table.config);
	mkdirSync(join(project, "sub"));

	for (const c of table.cases) {
		test(c.name, () => {
			const v = decide({ kind: "bash", command: c.command }, realCtx(join(project, c.dir ?? ""), c.env ?? {}));
			if (c.queued === null) return expect(v).toEqual({ allow: true });
			expect(v.allow).toBe(false);
			if (!v.allow) expect(v.message.split("\n")[1]).toBe(`  ${c.queued}`);
		});
	}

	test("a project with no atlas.yaml is left alone", () => {
		expect(bash("bun run check").allow).toBe(true);
	});

	for (const lifted of ["heavy", "all"] as const) {
		test(`the maintainer's override of ${lifted} lets the direct run through`, () => {
			const call: Call = { kind: "bash", command: "bun run check" };
			const ctx = realCtx(project, {});
			expect(decide(call, ctx)).toMatchObject({ allow: false, action: "heavy" });
			expect(decide(call, { ...ctx, override: new Set([lifted]) })).toEqual({ allow: true });
		});
	}
});
