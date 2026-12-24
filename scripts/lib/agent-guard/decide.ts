// The guard's one decision function: a tool call in, allow or deny out. A denial names the exact fix.
// Rules (docs/contributing.md "Agent guards"): write only inside your own worktree; never push to main or release/*,
// force-push, merge a PR, `git stash`, or delete branches and tags; never delete, move or force-remove a worktree that is
// not yours. A maintainer lifts one rule for a whole session with `ATLAS_MAINTAINER_OK=<action>` in the environment the
// session was launched with; commands cannot set it. A session that runs in no checkout ("outside mode") is decided by
// the rules about checkouts only.
import { basename, isAbsolute, join, relative, sep } from "node:path";
import { type Ctx, OVERRIDE_ENV } from "./context";
import { checkoutOfGitDirectory, deleteVerdict, foreignCheckout } from "./checkouts";
import { astEditWrites, lspWrites } from "./payload";
import { type InlineHooks, inlineVerdict, type Lang } from "./inline";
import { inside } from "./paths";
import { parseShell, type Segment } from "./shell";
import { expand, LOOP, refersToLoop, type State, underTemp, unresolved, unresolvedVerdict } from "./unresolved";
import { ALLOW, deny, type Verdict } from "./verdict";
import { worktreeVerdict } from "./worktree";

export type { Action } from "./context";
export type { Verdict } from "./verdict";

export type Call =
	| { kind: "write"; paths: string[]; cwd?: string }
	| { kind: "bash"; command: string; cwd?: string }
	| { kind: "eval"; language: "py" | "js"; code: string; cwd?: string }
	/** An MCP tool that merges, or queues, a pull request. */
	| { kind: "merge"; cwd?: string }
	/** A tool call that changes files the guard cannot tell from its input. */
	| { kind: "unreadable"; tool: string; cwd?: string };

// The REST merge endpoint and the GraphQL mutations that merge: at once, by auto-merge, or through the merge queue
// (taking a pull request out of the queue undoes a maintainer's merge, so it is refused too).
const MERGE_API = /pulls\/\d+\/merge\b|mergePullRequest|enablePullRequestAutoMerge|enqueuePullRequest|dequeuePullRequest/;
const MERGE_TOOL = /(?:merge|enqueue|dequeue)[_-]?pull[_-]?request|auto[_-]?merge/i;
const MERGE_MUTATION = /\bmutation\b[\s\S]*?\b(?:merge|enqueue|dequeue)PullRequest\b|\bmutation\b[\s\S]*?\benablePullRequestAutoMerge\b/;

/** Does a call to the tool `name` with this input (JSON or command line text) merge or queue a pull request? */
export const mergingTool = (name: string, input: string): boolean => MERGE_TOOL.test(name) || (/github|graphql/i.test(name) && MERGE_MUTATION.test(input));

const MERGE_REFUSED = "refused: agents never merge a pull request (no `gh pr merge`, no `bun run pr:merge`, no API merge, no auto-merge, no merge queue). Leave it open and tell the maintainer it is ready; a maintainer merges it. `bun run pr:merge <N> --dry-run` is fine: it only prints what it would do.";

// ── file writes ────────────────────────────────────────────────────────────────────────────────────────────────

/** Why the guard refuses a write to the real path `abs`, or `undefined` when it is fine. */
function writeBlock(ctx: Ctx, abs: string): string | undefined {
	const t = ctx.tree();
	if (!t) return undefined;
	if (t.primary) {
		if (!t.denyPrimary || !inside(t.root, abs)) return undefined;
		return `refused: ${abs} is in the main checkout ${t.root}, which is kept free of agent edits (git config atlas.agentWrites=deny). Work in your own worktree: git worktree add --lock --reason "owner=session:${ctx.session ?? "<your-session-id>"} <short-name>" -b <type/short-desc> <dir> origin/main, then use absolute paths under <dir>.`;
	}
	if (inside(t.root, abs)) {
		if (relative(t.root, abs).split(sep)[0] !== ".git") return undefined;
		return `refused: ${abs} is git's own data for your worktree (hooks, config, HEAD); change it with git commands, not by editing files.`;
	}
	const other = t.all.find((w) => w !== t.root && inside(w, abs));
	if (other) {
		const kind = other === t.main ? "the main checkout" : "another worktree";
		return `refused: ${abs} is in ${kind} ${other}, outside your worktree ${t.root}; use the absolute path under your worktree: ${join(t.root, relative(other, abs))}`;
	}
	if (ctx.scratch.some((d) => inside(d, abs))) return undefined;
	return `refused: ${abs} is outside your worktree ${t.root}; use the absolute path under your worktree (or the temp dir for scratch files).`;
}

function writeVerdict(ctx: Ctx, raw: string, base: string): Verdict | undefined {
	if (/[$`]/.test(raw) || raw.startsWith("/dev/") || raw === "NUL") return undefined; // cannot be resolved statically
	const glob = raw.search(/[*?[{]/);
	const msg = writeBlock(ctx, ctx.physical(glob < 0 ? raw : raw.slice(0, glob) || ".", base));
	return msg ? deny(ctx, "write", msg) : undefined;
}

// ── shell commands ─────────────────────────────────────────────────────────────────────────────────────────────

const WRAPPERS: Record<string, true> = { env: true, command: true, exec: true, nohup: true, time: true, builtin: true, sudo: true, doas: true, caffeinate: true };
/** Words that open a command inside a compound statement: `for x in a; do git push; done`. */
const KEYWORDS: Record<string, true> = { do: true, then: true, else: true, elif: true, if: true, while: true, until: true, "!": true, "{": true };

/** The command proper, without env assignments, `sudo`, `nice`, `timeout`, `atlas run --heavy --`… in front of it. */
function unwrap(words: string[]): { words: string[]; env: Record<string, string> } {
	let w = [...words];
	const env: Record<string, string> = {};
	for (let n = 0; n < 8 && w.length; n++) {
		while (w.length && (Object.hasOwn(KEYWORDS, w[0]) || /^[A-Za-z_][A-Za-z0-9_]*=/.test(w[0]))) {
			const set = /^([A-Za-z_][A-Za-z0-9_]*)=(.*)$/s.exec(w[0]);
			if (set) env[set[1]] = set[2];
			w.shift();
		}
		const c = cmdName(w[0]);
		if (Object.hasOwn(WRAPPERS, c)) {
			w.shift();
			while (w[0]?.startsWith("-")) {
				const f = w.shift() as string;
				if ((c === "sudo" && /^-[ugCp]$/.test(f)) || (c === "env" && f === "-u")) w.shift();
			}
		} else if (c === "nice") {
			w.shift();
			if (w[0] === "-n") w.splice(0, 2);
			else if (/^-\d+$/.test(w[0] ?? "")) w.shift();
		} else if (c === "timeout") {
			w.shift();
			while (w[0]?.startsWith("-")) w.shift();
			w.shift();
		} else if (c === "atlas" && w[1] === "run") {
			const k = w.indexOf("--");
			if (k < 0) break;
			w = w.slice(k + 1);
		} else if (c === "heavy.sh") w.shift();
		else break;
	}
	return { words: w, env };
}

const cmdName = (w: string | undefined): string => basename(w ?? "").replace(/\.exe$/i, "");

/** Git subcommands that change the files of the checkout they run in. */
const MUTATES_TREE: Record<string, true> = Object.fromEntries(
	["add", "rm", "mv", "commit", "checkout", "switch", "restore", "reset", "merge", "rebase", "pull", "cherry-pick", "revert", "apply", "am", "clean", "stash"].map((s) => [s, true as const]),
);

function pushVerdict(ctx: Ctx, args: string[], dir: string): Verdict | undefined {
	const pos: string[] = [];
	let force = false;
	let del = false;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--no-verify") {
			const v = deny(ctx, "push", "refused: git push --no-verify skips the repo's pre-push guard; remove the flag.");
			if (v) return v;
		} else if (a === "--all" || a === "--mirror") {
			const v = deny(ctx, "push", `refused: git push ${a} pushes main as well; push your branch by name (git push -u origin <branch>).`);
			if (v) return v;
		} else if (a === "--delete" || a === "--prune") del = true;
		else if (a === "--force" || a.startsWith("--force-with-lease") || a === "--force-if-includes") force = true;
		else if (/^-[a-zA-Z]+$/.test(a)) {
			if (a.includes("f")) force = true;
			if (a.includes("d")) del = true;
		} else if (["--repo", "-o", "--push-option", "--receive-pack", "--exec"].includes(a)) i++;
		else if (!a.startsWith("-")) pos.push(a);
	}
	const refspecs = pos.slice(1);
	const cur = ctx.branch(dir);
	const dests: string[] = [];
	if (refspecs.length === 0) dests.push(cur ?? "");
	for (let spec of refspecs) {
		if (spec.startsWith("+")) {
			force = true;
			spec = spec.slice(1);
		}
		const [src, dst] = spec.includes(":") ? (spec.split(":", 2) as [string, string]) : [spec, spec];
		if (src === "") del = true;
		const dest = (dst || src) === "HEAD" ? (cur ?? "") : dst || src;
		dests.push(dest.replace(/^refs\/heads\//, ""));
	}
	for (const dest of dests) {
		if (/^(main|master)$/.test(dest) || dest.startsWith("release/") || dest.includes("*")) {
			const v = deny(ctx, "push", `refused: git push to ${dest || "the current branch"}. main and release/* change only through a reviewed pull request: push your branch (git push -u origin <type/short-desc>) and open a draft PR (gh pr create --draft).`);
			if (v) return v;
		}
	}
	if (force) {
		const v = deny(ctx, "force-push", "refused: force-push rewrites remote history and can destroy other people's commits. Push a new commit instead (git push); if a rebase really is needed, ask the maintainer.");
		if (v) return v;
	}
	if (del) return deny(ctx, "delete", "refused: deleting remote branches or tags is a maintainer action; leave the branch, GitHub removes it when the PR merges.");
	return undefined;
}

/** Does `git <sub> <rest>` throw away work: uncommitted changes or untracked files. */
function discards(sub: string, rest: string[]): boolean {
	const has = (long: RegExp, short?: string) => rest.some((a) => long.test(a) || (short !== undefined && /^-[a-zA-Z]+$/.test(a) && a.includes(short)));
	switch (sub) {
		case "reset":
			return has(/^--(?:hard|merge|keep)$/);
		case "clean":
			return has(/^--force$/, "f") && !has(/^--dry-run$/, "n");
		case "checkout":
			return has(/^(?:--force|--|\.)$/, "f");
		case "switch":
			return has(/^--(?:force|discard-changes)$/, "f");
		case "restore":
			return !has(/^--staged$/, "S") || has(/^--worktree$/, "W");
		case "rm":
			return !has(/^--(?:cached|dry-run)$/, "n");
		default:
			return false;
	}
}

/** `git <sub>` changes the files of the checkout containing `dir`: refuse it when that is not yours. */
function mutationVerdict(ctx: Ctx, sub: string, dir: string): Verdict | undefined {
	if (ctx.tree()) {
		const msg = writeBlock(ctx, dir);
		return msg ? deny(ctx, "write", msg.replace(/^refused: [^ ]+ /, `refused: git ${sub} would change files in ${dir}, which `)) : undefined;
	}
	// Outside mode: the session runs in no checkout, so every checkout is someone else's.
	const other = foreignCheckout(ctx, dir);
	if (!other) return undefined;
	return deny(ctx, "write", `refused: git ${sub} would change files in the checkout ${other}, which is not yours: this session runs in no checkout, and a checkout belongs to the session that works in it. Do your work in a worktree you create (git worktree add --lock --reason "owner=session:${ctx.session ?? "<your-session-id>"} <short-name>" …).`);
}

function gitVerdict(ctx: Ctx, args: string[], state: State, env: Record<string, string>): Verdict | undefined {
	let dir = state.cwd;
	// Set while the checkout the command acts on cannot be told.
	let lost = state.lost;
	const chooses = (v: string | undefined) => {
		if (v === undefined) return;
		if (/[$`]/.test(v)) lost = v;
		else if (isAbsolute(v) || v.startsWith("~")) lost = undefined;
	};
	chooses(env.GIT_DIR);
	chooses(env.GIT_WORK_TREE);
	const known = (v: string | undefined) => (v !== undefined && !/[$`]/.test(v) ? ctx.physical(v, dir) : undefined); // a variable cannot be read
	let workTree = known(env.GIT_WORK_TREE);
	let gitDir = known(env.GIT_DIR);
	let i = 0;
	for (; i < args.length; i++) {
		const a = args[i];
		const [flag, joined] = /^--(?:work-tree|git-dir)=/.test(a) ? [a.slice(0, a.indexOf("=")), a.slice(a.indexOf("=") + 1)] : [a, undefined];
		if (flag === "-C" || flag === "--work-tree" || flag === "--git-dir") {
			const value = joined ?? args[++i] ?? ".";
			chooses(value);
			const to = ctx.physical(value, dir);
			if (flag === "-C") dir = to;
			else if (flag === "--work-tree") workTree = to;
			else gitDir = to;
		} else if (a === "-c") {
			if (/^core\.hookspath=/i.test(args[++i] ?? "")) {
				const v = deny(ctx, "push", "refused: git -c core.hooksPath=… switches off the repo's git hooks (the pre-push guard); remove it.");
				if (v) return v;
			}
		} else if (["--namespace", "--super-prefix", "--exec-path"].includes(a)) i++;
		else if (!a.startsWith("-")) break;
	}
	// The checkout a command acts on: `--work-tree` wins, then the checkout that owns `--git-dir`. With only a git dir, git
	// also treats the current directory as the work tree, so both are affected.
	const touched = new Set<string>();
	if (workTree !== undefined) dir = workTree;
	else if (gitDir !== undefined) {
		touched.add(dir);
		dir = checkoutOfGitDirectory(ctx, gitDir) ?? dir;
	}
	touched.add(dir);
	const sub = args[i];
	const rest = args.slice(i + 1);
	if (lost !== undefined && sub !== undefined && discards(sub, rest)) {
		const v = unresolvedVerdict(ctx, `git ${sub}`, lost);
		if (v) return v;
	}
	if (sub !== undefined && Object.hasOwn(MUTATES_TREE, sub) && !(sub === "stash" && ["list", "show"].includes(rest[0]))) {
		for (const d of touched) {
			const v = mutationVerdict(ctx, sub, d);
			if (v) return v;
		}
	}
	switch (sub) {
		case "worktree":
			return worktreeVerdict(ctx, rest, dir);
		case "stash":
			if (["list", "show"].includes(rest[0])) return undefined;
			return deny(ctx, "stash", "refused: git stash is shared by every worktree of this repository (one refs/stash), so another agent's `git stash pop` applies your work. Commit a WIP commit on your branch, or save a patch: git diff > /tmp/x.patch, and apply it with git apply.");
		case "push":
			return pushVerdict(ctx, rest, dir);
		case "branch":
			if (rest.some((a) => a === "--delete" || /^-[a-zA-Z]*[dD][a-zA-Z]*$/.test(a))) return deny(ctx, "delete", "refused: deleting branches is a maintainer action; leave it, `git worktree remove` and the PR merge clean up.");
			return undefined;
		case "tag":
			if (rest.some((a) => a === "--delete" || a === "--force" || /^-[a-zA-Z]*[dfD][a-zA-Z]*$/.test(a))) return deny(ctx, "delete", "refused: deleting or moving a tag is a maintainer action (v* tags are immutable); create a new tag instead.");
			return undefined;
		case "update-ref":
			return rest.includes("-d") ? deny(ctx, "delete", "refused: git update-ref -d deletes a ref; that is a maintainer action.") : undefined;
		case "config": {
			const words = rest.filter((a) => !a.startsWith("-")).map((a) => a.toLowerCase());
			const read = words[0] === "get" || words[0] === "list" || rest.some((a) => ["--get", "--get-all", "--get-regexp", "--list", "-l"].includes(a));
			if (read) return undefined;
			const section = rest.some((a) => /^(?:--)?(?:remove|rename)-section$/.test(a));
			const key = words.find((w) => (section ? w === "atlas" || w === "core" : w === "core.hookspath" || w === "atlas.agentwrites" || w === "atlas.agentguard"));
			return key ? deny(ctx, "config", `refused: ${key} configures the agent guards; only a maintainer changes it.`) : undefined;
		}
		default:
			return undefined;
	}
}

function ghVerdict(ctx: Ctx, args: string[], input: string | undefined): Verdict | undefined {
	const pos = args.filter((a) => !a.startsWith("-"));
	const merge = () => deny(ctx, "merge", MERGE_REFUSED);
	if (pos[0] === "pr" && pos[1] === "merge") return merge();
	if (pos[0] === "api") {
		const text = args.join(" ");
		if (MERGE_API.test(`${text} ${input ?? ""}`)) return merge();
		if (/(-X|--method)[ =]?DELETE/i.test(text) && /git\/refs\//.test(text)) return deny(ctx, "delete", "refused: deleting branches or tags through the API is a maintainer action.");
	}
	return undefined;
}

/** Commands whose arguments are files they create, change or delete. `last`: only the destination. */
const WRITERS: Record<string, "all" | "last"> = { rm: "all", rmdir: "all", unlink: "all", touch: "all", mkdir: "all", tee: "all", truncate: "all", mv: "all", cp: "last", install: "last", ln: "last" };
/** Commands that remove or move what their path arguments name (lower case: PowerShell's aliases are case-insensitive). */
const DELETERS: Record<string, true> = Object.fromEntries(["rm", "rmdir", "unlink", "mv", "trash", "trash-put", "shred", "remove-item", "ri", "del", "erase", "rd", "move-item"].map((c) => [c, true as const]));
/** `chmod -R 000 <dir>` leaves a checkout unusable; it is treated as a delete. */
const PERMISSION = new Set(["chmod", "chown", "chgrp"]);
/** What `find -exec` can run on the files it finds that changes them (a write, short of a delete). */
const EXEC_WRITERS = new Set(["sed", "perl", "install", "cp", "ln", "touch", "tee", "dd", "rsync"]);
const SHELLS = new Set(["bash", "sh", "zsh", "dash"]);
const VALUE_FLAGS = new Set(["-m", "-s", "-t", "-d", "-r", "-o", "-g"]);

function writerPaths(cmd: string, args: string[]): string[] {
	const paths: string[] = [];
	let target: string | undefined;
	let afterDashes = false;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (!afterDashes && a === "--") afterDashes = true;
		else if (!afterDashes && (a === "-t" || a === "--target-directory") && WRITERS[cmd] === "last") target = args[++i] ?? "";
		else if (!afterDashes && a.startsWith("--target-directory=")) target = a.slice("--target-directory=".length);
		else if (!afterDashes && a.startsWith("-")) {
			if (VALUE_FLAGS.has(a) && cmd !== "cp" && cmd !== "mv" && cmd !== "rm") i++;
		} else paths.push(a);
	}
	if (target !== undefined) return [target];
	const named = paths.filter(Boolean);
	return WRITERS[cmd] === "last" ? named.slice(-1) : named;
}

/** Long `rsync` options whose value is the next word, so it is not mistaken for a path. */
const RSYNC_VALUE_FLAGS: Record<string, true> = Object.fromEntries(
	["rsh", "exclude", "include", "filter", "exclude-from", "include-from", "files-from", "rsync-path", "log-file", "backup-dir", "suffix", "chmod", "chown", "timeout", "link-dest", "compare-dest", "copy-dest", "temp-dir", "partial-dir", "max-size", "min-size", "max-delete", "bwlimit", "port", "password-file", "out-format"].map((f) => [`--${f}`, true as const]),
);

/** `rsync`: the destination is written; `--delete*` removes what is there, `--remove-source-files` what it copied from. */
function rsyncVerdict(ctx: Ctx, args: string[], state: State): Verdict | undefined {
	const paths: string[] = [];
	let del = false;
	let moves = false;
	let dry = false;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--dry-run" || /^-[^-efBTM]*n/.test(a)) dry = true;
		if (/^--(?:del|delete(?:-[a-z-]+)?)$/.test(a)) del = true;
		else if (a === "--remove-source-files") moves = true;
		else if (Object.hasOwn(RSYNC_VALUE_FLAGS, a) || /^-[a-zA-Z]*[efBTM]$/.test(a)) i++;
		else if (a && !a.startsWith("-")) paths.push(a);
	}
	if (paths.length < 2) return undefined; // one path only lists it
	const local = (p: string) => !/^(?:rsync:\/\/|[^/\\]{2,}:)/.test(p); // `host:path` is remote, `C:\x` is not
	const dest = paths[paths.length - 1];
	if (local(dest)) {
		if (del && !dry && unresolved(state, dest) && !underTemp(ctx, dest)) {
			const lost = unresolvedVerdict(ctx, "rsync --delete", dest);
			if (lost) return lost;
		}
		const v = writeVerdict(ctx, dest, state.cwd) ?? (del && !dry ? deleteVerdict(ctx, dest, state.cwd, "rsync --delete into") : undefined);
		if (v) return v;
	}
	if (!moves || dry) return undefined;
	return firstVerdict(paths.slice(0, -1).filter(local), (p) => deleteVerdict(ctx, p, state.cwd, "rsync --remove-source-files on"));
}

/** The first of `paths` that `check` refuses. */
function firstVerdict(paths: string[], check: (p: string) => Verdict | undefined): Verdict | undefined {
	for (const p of paths) {
		const v = check(p);
		if (v) return v;
	}
	return undefined;
}

const isScript = (w: string) => /^(?:python[\d.]*|node|nodejs|bun|deno|perl|ruby)$/.test(w);

const langOf = (cmd: string): Lang => (cmd.startsWith("python") ? "py" : cmd === "perl" ? "perl" : cmd === "ruby" ? "ruby" : "js");
/** The option that puts the program on the command line. */
const INLINE_FLAG: Record<Lang, RegExp> = { py: /^-[A-Za-z]*c$/, js: /^(?:-[ep]|--eval|--print)$/, perl: /^-[A-Za-z]*[eE]$/, ruby: /^-[A-Za-z]*[eE]$/ };

/** `python -c`, `node -e`, `perl -e`, `ruby -e`, `deno eval`: the code string and its language. */
function inlineCode(cmd: string, args: string[]): { code: string; lang: Lang } | undefined {
	if (!isScript(cmd)) return undefined;
	const lang = langOf(cmd);
	if (cmd === "deno") return args[0] === "eval" && args[1] !== undefined ? { code: args.slice(1).filter((a) => !a.startsWith("-")).join("\n"), lang } : undefined;
	const code: string[] = [];
	args.forEach((a, k) => {
		if (INLINE_FLAG[lang].test(a) && args[k + 1] !== undefined) code.push(args[k + 1]);
	});
	return code.length ? { code: code.join("\n"), lang } : undefined;
}

/** What the command line feeds a command on stdin: its heredoc or here-string, or what `cat`/`echo`/`printf` pipe to it. */
function fedInput(segment: Segment, before: Segment | undefined): string | undefined {
	if (segment.stdin !== undefined) return segment.stdin;
	if (!before?.piped) return undefined;
	const [first, ...args] = unwrap(before.words).words;
	const cmd = cmdName(first);
	if (cmd === "cat") return args.every((a) => a.startsWith("-")) ? before.stdin : undefined;
	if (cmd === "echo" || cmd === "printf") return args.filter((a) => !/^-[neE]+$/.test(a)).join(" ").replaceAll("\\n", "\n");
	return undefined;
}

/** Does this shell or interpreter read its program from stdin (`bash`, `sh -s`, `python3 -`, `node`, `bun run -`)? */
function stdinProgram(cmd: string, args: string[]): Lang | "shell" | undefined {
	if (cmd === "source" || cmd === ".") return args[0] === "/dev/stdin" ? "shell" : undefined;
	const program = SHELLS.has(cmd) ? "shell" : isScript(cmd) ? langOf(cmd) : undefined;
	if (!program) return undefined;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "-" || a === "/dev/stdin") return program;
		if (!/^[-+]/.test(a)) {
			if ((cmd === "bun" || cmd === "deno") && a === "run") continue;
			return undefined; // a script file: stdin is its input
		}
		if (program === "shell") {
			if (/^-[a-z]*c/.test(a)) return undefined;
			if (/^-[a-zA-Z]*s/.test(a)) return program;
			if (/^[-+][a-zA-Z]*[oO]$/.test(a)) i++;
		} else if (INLINE_FLAG[program].test(a) || (program === "py" && a.startsWith("-m"))) return undefined;
		else if (/^(?:-[WXrI]|--require|--import)$/.test(a)) i++;
	}
	return program;
}

function walk(ctx: Ctx, segments: Segment[], state: State): Verdict | undefined {
	for (let k = 0; k < segments.length; k++) {
		const seg = segments[k];
		for (const target of seg.writes) {
			const v = writeVerdict(ctx, expand(ctx, state, target), state.cwd);
			if (v) return v;
		}
		const u = unwrap(seg.words.map((w) => expand(ctx, state, w)));
		if (!u.words.length) {
			Object.assign(state.env, u.env); // a bare `GIT_DIR=x` lasts for the rest of the script
			continue;
		}
		const env = { ...state.env, ...u.env };
		const words = u.words;
		const cmd = cmdName(words[0]);
		const lc = cmd.toLowerCase();
		const args = words.slice(1);
		let v: Verdict | undefined;
		const input = fedInput(seg, segments[k - 1]);
		const program = input === undefined ? undefined : stdinProgram(cmd, args);
		// `bun run pr:merge` (and the merge queue trial) merge in subprocesses the command text never shows; only --dry-run is harmless.
		if (/^(bun|bunx|npm|npx|pnpm|yarn|node|tsx)$/.test(cmd) && /(^|\s)pr:merge(\s|$)|pr-merge\.ts|merge-queue-trial\.ts/.test(args.join(" ")) && !args.includes("--dry-run")) {
			v = deny(ctx, "merge", MERGE_REFUSED);
		} else if (program === "shell") v = walk(ctx, parseShell(input as string), { ...state, env: { ...env } });
		else if (program) v = inlineVerdict(input as string, program, inlineHooks(ctx, state));
		else if (cmd === "cd" || cmd === "pushd") v = cdVerdict(ctx, args, state);
		else if (cmd === "export" || cmd === "local" || cmd === "readonly" || cmd === "declare") {
			for (const a of args) {
				const set = /^([A-Za-z_][A-Za-z0-9_]*)=(.*)$/s.exec(a);
				if (set) state.env[set[1]] = set[2];
			}
		} else if (cmd === "for") state.env[args[0] ?? ""] = LOOP;
		else if (cmd === "read") {
			for (const a of args) if (/^[A-Za-z_]\w*$/.test(a)) state.env[a] = LOOP;
		} else if (cmd === "lsp" || cmd === "ast_edit") v = toolVerdict(ctx, cmd, args, seg.stdin, state);
		else if (cmd === "git") v = gitVerdict(ctx, args, state, env);
		else if (cmd === "gh") v = ghVerdict(ctx, args, input);
		else if (cmd === "curl") {
			const text = `${args.join(" ")} ${input ?? ""}`;
			if (/api\.github\.com|\/api\/(?:v3|graphql)\b/.test(text) && MERGE_API.test(text)) v = deny(ctx, "merge", MERGE_REFUSED);
		} else if (cmd.startsWith("mcp-")) {
			// An MCP server mounted as a command: `mcp-github merge_pull_request …`.
			if (mergingTool(`${cmd} ${args[0] ?? ""}`, args.join(" "))) v = deny(ctx, "merge", MERGE_REFUSED);
		}
		else if (SHELLS.has(cmd)) {
			const c = args.findIndex((a) => /^-[a-z]*c[a-z]*$/.test(a));
			if (c >= 0 && args[c + 1] !== undefined) v = walk(ctx, parseShell(args[c + 1]), { ...state, env: { ...env } });
		} else if (cmd === "eval") v = walk(ctx, parseShell(args.join(" ")), { ...state, env: { ...env } });
		else if (cmd === "dd") {
			for (const a of args) if (a.startsWith("of=") && (v = writeVerdict(ctx, a.slice(3), state.cwd))) break;
		} else if (cmd === "find") v = findVerdict(ctx, args, state);
		else if (cmd === "rsync") v = rsyncVerdict(ctx, args, state);
		else if (cmd === "xargs" || cmd === "parallel") v = xargsVerdict(ctx, cmd, args, segments[k - 1], state);
		else if (PERMISSION.has(lc)) {
			if (args.some((a) => /^-[A-Za-z]*[Rr]|^--recursive$/.test(a))) v = firstVerdict(args.filter((a) => !a.startsWith("-")).slice(1), (p) => deleteVerdict(ctx, p, state.cwd, `${cmd} -R on`));
		} else if (cmd === "sed" || cmd === "perl") {
			const inPlace = args.some((a) => (cmd === "sed" ? /^-[A-Za-z]*i|^--in-place/ : /^-[A-Za-z]*i/).test(a));
			const code = inlineCode(cmd, args);
			if (code) v = inlineVerdict(code.code, code.lang, inlineHooks(ctx, state));
			if (!v && inPlace) v = firstVerdict(inPlaceFiles(cmd, args), (p) => writeVerdict(ctx, p, state.cwd));
		} else if (isScript(cmd)) {
			const code = inlineCode(cmd, args);
			if (code) v = inlineVerdict(code.code, code.lang, inlineHooks(ctx, state));
		} else if (Object.hasOwn(WRITERS, cmd) || Object.hasOwn(DELETERS, lc)) {
			const paths = writerPaths(cmd, args);
			v = bulkVerdict(ctx, lc, args, paths, state);
			if (!v && Object.hasOwn(WRITERS, cmd)) v = firstVerdict(paths, (p) => writeVerdict(ctx, p, state.cwd));
			if (!v && Object.hasOwn(DELETERS, lc)) {
				const gone = lc === "mv" || lc === "move-item" ? paths.slice(0, -1).concat(args.includes("-t") ? paths.slice(-1) : []) : paths;
				v = firstVerdict(gone, (p) => deleteVerdict(ctx, p, state.cwd, `${cmd}`));
			}
		}
		if (v) return v;
	}
	return undefined;
}

/** Removers that take whole trees (lower case, PowerShell's aliases included). */
const REMOVERS: Record<string, true> = Object.fromEntries(["rm", "trash", "trash-put", "shred", "remove-item", "ri", "del", "erase", "rd"].map((c) => [c, true as const]));

/** A recursive, glob or loop delete whose target cannot be told: it may be a checkout that is not yours. */
function bulkVerdict(ctx: Ctx, cmd: string, args: string[], paths: string[], state: State): Verdict | undefined {
	if (!Object.hasOwn(REMOVERS, cmd)) return undefined;
	const recursive = args.some((a) => (cmd === "rm" ? /^-[a-zA-Z]*[rR]|^--recursive$/ : /^(?:-r\w*|\/s)$/i).test(a));
	const lost = paths.find((p) => unresolved(state, p) && !underTemp(ctx, p) && (recursive || /[*?[]/.test(p) || refersToLoop(state, p)));
	return lost === undefined ? undefined : unresolvedVerdict(ctx, `${cmd}${recursive ? " -r" : ""}`, state.lost !== undefined && !/[$`]/.test(lost) ? state.lost : lost);
}

/** The arguments of omp's `lsp` and `ast_edit` run as commands, or `undefined` when they cannot all be read. */
function toolInput(args: string[], stdin: string | undefined): Record<string, unknown> | undefined {
	const input: Record<string, unknown> = {};
	const paths: string[] = [];
	const merge = (json: string | undefined): boolean => {
		try {
			Object.assign(input, JSON.parse(json ?? ""));
			return true;
		} catch {
			return false;
		}
	};
	for (let i = 0; i < args.length; i++) {
		const [flag, joined] = /^--[\w-]+=/.test(args[i]) ? [args[i].slice(0, args[i].indexOf("=")), args[i].slice(args[i].indexOf("=") + 1)] : [args[i], undefined];
		if (flag === "-j" || flag === "--json") {
			const v = joined ?? args[++i];
			if (!merge(v === "-" ? stdin : v)) return undefined;
		} else if (flag === "-" || flag.startsWith("@")) {
			if (!merge(flag === "-" ? stdin : undefined)) return undefined;
		} else if (flag === "--paths") {
			if (joined !== undefined) paths.push(joined);
			else while (args[i + 1] !== undefined && !/^(?:-|@)/.test(args[i + 1])) paths.push(args[++i]);
			if (args[i + 1]?.startsWith("@")) return undefined;
		} else if (flag === "--apply" || flag === "--no-apply") input.apply = flag === "--apply" && joined !== "false";
		else if (flag.startsWith("--")) input[flag.slice(2).replaceAll("-", "_")] = joined ?? args[++i];
		else if (!flag.startsWith("-")) input.action ??= flag;
	}
	if (paths.length) input.paths = paths;
	return input;
}

/** `lsp` and `ast_edit` inside `bash` are decided like the tools: what they would change is written. */
function toolVerdict(ctx: Ctx, tool: "lsp" | "ast_edit", args: string[], stdin: string | undefined, state: State): Verdict | undefined {
	if (args.includes("--help") || args.includes("-h")) return undefined;
	const input = toolInput(args, stdin);
	const paths = input && (tool === "lsp" ? lspWrites(input) : astEditWrites(input));
	const lost = paths ? paths.find((p) => unresolved(state, p)) : args.join(" ");
	if (lost !== undefined) return unresolvedVerdict(ctx, tool, lost);
	return firstVerdict(paths as string[], (p) => writeVerdict(ctx, p, state.cwd));
}

/** The files `sed -i` / `perl -i` edit: the positional arguments after the script. */
function inPlaceFiles(cmd: string, args: string[]): string[] {
	const files: string[] = [];
	let scripted = false;
	for (let k = 0; k < args.length; k++) {
		const a = args[k];
		if (/^-[A-Za-z]*[ef]$/.test(a) || (cmd === "perl" && /^-[A-Za-z]*E$/.test(a))) {
			scripted = true;
			k++;
		} else if (/^--(?:expression|file)/.test(a)) {
			scripted = true;
			if (!a.includes("=")) k++;
		} else if (a && !a.startsWith("-")) files.push(a);
	}
	return scripted ? files : files.slice(1);
}

/** `find <roots> -delete` and `-exec rm|mv|chmod|sed -i … {}`: what it does to every file under the roots. */
function findVerdict(ctx: Ctx, args: string[], state: State): Verdict | undefined {
	let i = 0;
	while (/^-(?:[HLP]|O\d|D)/.test(args[i] ?? "")) i++;
	const roots: string[] = [];
	for (; i < args.length && !/^(?:-|\(|!|\))/.test(args[i]); i++) roots.push(args[i]);
	if (!roots.length) roots.push(".");
	const execs: string[][] = [];
	let del = false;
	for (; i < args.length; i++) {
		if (args[i] === "-delete") del = true;
		else if (/^-(?:exec|execdir|ok|okdir)$/.test(args[i])) {
			const end = args.findIndex((a, k) => k > i && (a === ";" || a === "+"));
			execs.push(args.slice(i + 1, end < 0 ? args.length : end));
			i = end < 0 ? args.length : end;
		}
	}
	const lost = roots.find((r) => unresolved(state, r) && !underTemp(ctx, r));
	const gone = (what: string) => (lost === undefined ? firstVerdict(roots, (r) => deleteVerdict(ctx, r, state.cwd, what)) : unresolvedVerdict(ctx, what.replace(/ under$/, ""), state.lost ?? lost));
	if (del) {
		const v = gone("find -delete under");
		if (v) return v;
	}
	for (const exec of execs) {
		const c = cmdName(exec[0]).toLowerCase();
		let v: Verdict | undefined;
		if (Object.hasOwn(DELETERS, c) || PERMISSION.has(c)) v = gone(`find -exec ${c} under`);
		else if (SHELLS.has(c)) {
			const script = exec[exec.findIndex((a) => /^-[a-z]*c[a-z]*$/.test(a)) + 1];
			const risky = script !== undefined && parseShell(script).some((s) => {
				const w = unwrap(s.words).words;
				const n = cmdName(w[0]).toLowerCase();
				return Object.hasOwn(DELETERS, n) || PERMISSION.has(n);
			});
			if (risky) v = gone(`find -exec ${c} -c … under`);
		} else if (EXEC_WRITERS.has(c)) v = firstVerdict(roots, (r) => writeVerdict(ctx, r, state.cwd));
		if (v) return v;
	}
	return undefined;
}

/** `xargs`/`parallel` run a command on items that arrive on stdin: the fixed arguments, and what the command before the pipe names. */
function xargsVerdict(ctx: Ctx, tool: string, args: string[], before: Segment | undefined, state: State): Verdict | undefined {
	const items: string[] = [];
	let i = 0;
	for (; i < args.length && args[i].startsWith("-"); i++) if (/^-[ILnPsdEaJ]$|^--(?:replace|max-args|max-procs|delimiter|arg-file)$/.test(args[i]) && tool === "xargs") i++;
	let cmdWords = args.slice(i);
	const sep = cmdWords.indexOf(":::");
	if (sep >= 0) {
		items.push(...cmdWords.slice(sep + 1));
		cmdWords = cmdWords.slice(0, sep);
	}
	const words = unwrap(cmdWords).words;
	if (!words.length) return undefined;
	const v = walk(ctx, [{ words: cmdWords, writes: [] }], { ...state, env: { ...state.env } });
	if (v) return v;
	const c = cmdName(words[0]).toLowerCase();
	if (!Object.hasOwn(DELETERS, c) && !PERMISSION.has(c)) return undefined;
	const plain = (list: string[]) => list.filter((w) => !w.startsWith("-") && w !== "{}");
	const fixed = plain(words.slice(1));
	// Where the items come from: `:::`, or a pipe from `echo`, `printf` or `find`, whose arguments name them.
	const [first, ...fed] = before?.piped ? unwrap(before.words).words : [];
	const from = cmdName(first);
	let source = items;
	if (from === "echo" || from === "printf") source = plain(fed);
	else if (from === "find") {
		const end = fed.findIndex((a) => /^(?:-|\(|!)/.test(a));
		source = (end < 0 ? fed : fed.slice(0, end)).concat(end === 0 ? ["."] : []);
	}
	if (Object.hasOwn(REMOVERS, c) || c === "rmdir" || c === "unlink") {
		// `-I{} rm -rf /tmp/x/{}`: the items land under a fixed temp dir.
		const contained = fixed.length > 0 && fixed.every((p) => p.includes("{}") && underTemp(ctx, p.replace("{}", "$item")));
		const unknown = source.length === 0 && !contained ? "items read from stdin" : source.find((p) => unresolved(state, p) && !underTemp(ctx, p));
		if (unknown !== undefined) {
			const lost = unresolvedVerdict(ctx, `${tool} ${c}`, unknown);
			if (lost) return lost;
		}
	}
	return firstVerdict([...fixed.filter((p) => !p.includes("{}")), ...source], (p) => deleteVerdict(ctx, p, state.cwd, `${tool} ${c}`));
}

function inlineHooks(ctx: Ctx, state: State): InlineHooks {
	return {
		shell: (text) => {
			const guarded = parseShell(text).some((s) => GUARDED.has(cmdName(unwrap(s.words).words[0]).toLowerCase()));
			return guarded ? walk(ctx, parseShell(text), { ...state, env: { ...state.env } }) : undefined;
		},
		words: (w) => (GUARDED.has(cmdName(unwrap(w).words[0]).toLowerCase()) ? walk(ctx, [{ words: w, writes: [] }], { ...state, env: { ...state.env } }) : undefined),
		write: (p) => writeVerdict(ctx, p, state.cwd),
		del: (p) => writeVerdict(ctx, p, state.cwd) ?? deleteVerdict(ctx, p, state.cwd, "code that removes or moves"),
	};
}

/** Programs `walk` has rules for: a string literal that starts with one is decided as a command. */
const GUARDED = new Set([
	"git", "gh", "bun", "bunx", "npm", "npx", "pnpm", "yarn", "node", "tsx", "bash", "sh", "zsh", "dash", "eval", "cd", "pushd", "dd", "find",
	"xargs", "parallel", "curl", "lsp", "ast_edit", "chmod", "chown", "chgrp", "sed", "perl", "python", "python3", "ruby", "deno", "rsync", ...Object.keys(WRITERS), ...Object.keys(DELETERS),
]);

function cdVerdict(ctx: Ctx, args: string[], state: State): Verdict | undefined {
	const target = args.find((a) => a === "-" || !a.startsWith("-")) ?? ctx.home;
	if (target === "-" || /[$`]/.test(target)) {
		state.lost = target;
		return undefined;
	}
	if (isAbsolute(target) || target.startsWith("~")) state.lost = undefined;
	const abs = ctx.physical(target, state.cwd);
	state.cwd = abs;
	const t = ctx.tree();
	if (!t || t.primary || inside(t.root, abs)) return undefined;
	const other = t.all.find((w) => inside(w, abs));
	if (!other) return undefined;
	const kind = other === t.main ? "the main checkout" : "another worktree";
	return deny(ctx, "write", `refused: cd into ${kind} ${other} leaves your worktree ${t.root}, and everything after it would run there. Stay in ${t.root} (git -C ${t.root} …, absolute paths under it).`);
}

// ── entry point ────────────────────────────────────────────────────────────────────────────────────────────────

export function decide(call: Call, ctx: Ctx): Verdict {
	if (call.kind === "write") {
		for (const p of call.paths) {
			const v = writeVerdict(ctx, p, call.cwd ? ctx.physical(call.cwd) : ctx.cwd);
			if (v) return v;
		}
		return ALLOW;
	}
	if (call.kind === "merge") return deny(ctx, "merge", MERGE_REFUSED) ?? ALLOW;
	if (call.kind === "unreadable") {
		const msg = `refused: the guard cannot read which files this \`${call.tool}\` call changes, so it may be another checkout. Name every file in the form the tool documents (\`@@:open <path>\` at column zero for each file, or \`[path#TAG]\`), or pass \`path\`; for a new or whole file use \`write\`.`;
		return deny(ctx, "write", msg) ?? ALLOW;
	}
	if ((call.kind === "bash" ? call.command : call.code).includes(OVERRIDE_ENV)) {
		return { allow: false, action: "self-override", message: `refused: the ${call.kind === "bash" ? "command" : "code"} mentions ${OVERRIDE_ENV}. Only a maintainer sets it, in the environment the session was launched with. Remove it; if you need that action, ask the maintainer to run it or to relaunch the session with the override.` };
	}
	const base = call.cwd ? ctx.physical(call.cwd) : ctx.cwd;
	const state: State = { cwd: base, env: {} };
	if (call.kind === "eval") return inlineVerdict(call.code, call.language, inlineHooks(ctx, state)) ?? ALLOW;
	return walk(ctx, parseShell(call.command), state) ?? ALLOW;
}
