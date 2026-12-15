/**
 * The one line an approval card opens with: what the call will do, in plain words, for the calls crewmates make most.
 * It is a reading aid, never the decision: the tool and the whole input stay on the card one click away, so a call
 * is described only when it is exactly one plain, recognised call. Anything with more in it (a chain, a pipe, a
 * substitution, a glob, a flag that changes what the call does) has no headline and the card keeps its "Wants to run
 * <tool>" line. What the agent typed (paths, branches, titles) goes in as written, with unseen characters escaped.
 */
import { m } from "#lib/i18n/m.ts";
import { escapeUnseen } from "./taskView.ts";

/** Characters that make an unquoted word more than a literal (expansion, chaining, redirection, comments). */
const SHELL_SPECIAL = "&;|<>()$`*?[{}!";
const TITLE_MAX = 100;

/**
 * The words of a command line, or null when it is anything but plain words: an unquoted operator, expansion or glob, a
 * leading `~` or `#`, a line break, an unterminated quote, `$` or a backtick inside double quotes.
 */
export function shellWords(command: string): string[] | null {
	const words: string[] = [];
	let cur = "";
	let inWord = false;
	for (let i = 0; i < command.length; i++) {
		const c = command[i];
		if (c === "\n" || c === "\r") return null;
		if (c === " " || c === "\t") {
			if (inWord) words.push(cur);
			cur = "";
			inWord = false;
		} else if (c === "'") {
			const end = command.indexOf("'", i + 1);
			if (end < 0) return null;
			cur += command.slice(i + 1, end);
			inWord = true;
			i = end;
		} else if (c === '"') {
			let j = i + 1;
			for (; j < command.length && command[j] !== '"'; j++) {
				if ("$`\\!".includes(command[j])) return null;
				cur += command[j];
			}
			if (j >= command.length) return null;
			inWord = true;
			i = j;
		} else if (c === "\\") {
			if (i + 1 >= command.length || command[i + 1] === "\n") return null;
			cur += command[++i];
			inWord = true;
		} else if (SHELL_SPECIAL.includes(c) || (!inWord && (c === "~" || c === "#"))) {
			return null;
		} else {
			cur += c;
			inWord = true;
		}
	}
	if (inWord) words.push(cur);
	return words;
}

/** Flags of `gh pr create` that change nothing about what it does (`--web` opens a browser instead, so it is not here). */
const PR_CREATE_BOOL: Record<string, true> = {
	"--fill": true,
	"-f": true,
	"--fill-first": true,
	"--fill-verbose": true,
	"--draft": true,
	"-d": true,
	"--dry-run": true,
};
const PR_CREATE_VALUE: Record<string, true> = {
	"--title": true,
	"-t": true,
	"--repo": true,
	"-R": true,
	"--body": true,
	"-b": true,
	"--body-file": true,
	"-F": true,
	"--base": true,
	"-B": true,
	"--head": true,
	"-H": true,
	"--label": true,
	"-l": true,
	"--assignee": true,
	"-a": true,
	"--reviewer": true,
	"-r": true,
	"--milestone": true,
	"-m": true,
	"--project": true,
	"-p": true,
};
/** Flags of `gh pr merge` that only choose how (`--admin` skips the rules, so it is not here). */
const PR_MERGE_BOOL: Record<string, true> = {
	"--squash": true,
	"-s": true,
	"--merge": true,
	"-m": true,
	"--rebase": true,
	"-r": true,
	"--delete-branch": true,
	"-d": true,
	"--auto": true,
};

/** The flags of `args` (bool ones, and the value ones with their values) and the words that are neither; null on an unknown flag. */
function parseFlags(
	args: string[],
	bools: Record<string, true>,
	values: Record<string, true>,
): { flags: Map<string, string>; rest: string[] } | null {
	const flags = new Map<string, string>();
	const rest: string[] = [];
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (!a.startsWith("-")) {
			rest.push(a);
			continue;
		}
		const eq = a.startsWith("--") ? a.indexOf("=") : -1;
		const name = eq < 0 ? a : a.slice(0, eq);
		if (name in values) {
			const v = eq < 0 ? args[++i] : a.slice(eq + 1);
			if (v === undefined) return null;
			flags.set(name, v);
		} else if (name in bools && eq < 0) flags.set(name, "");
		else return null;
	}
	return { flags, rest };
}

const clip = (s: string) => (s.length > TITLE_MAX ? `${s.slice(0, TITLE_MAX)}…` : s);

function gitPush(args: string[]): string | null {
	const p = parseFlags(args, { "-u": true, "--set-upstream": true }, {});
	if (!p || p.rest.length !== 2) return null;
	const [remote, branch] = p.rest;
	// A refspec (`a:b`, `:b`, `+b`) is more than a branch name: the raw command is the card.
	if (!/^[A-Za-z0-9_][^\s:]*$/.test(branch) || !/^[A-Za-z0-9_]\S*$/.test(remote)) return null;
	return m.crew_chat_approval_headline_push({ branch: escapeUnseen(branch), remote: escapeUnseen(remote) });
}

function prCreate(args: string[]): string | null {
	const p = parseFlags(args, PR_CREATE_BOOL, PR_CREATE_VALUE);
	if (!p || p.rest.length) return null;
	const repo = p.flags.get("--repo") ?? p.flags.get("-R");
	const title = p.flags.get("--title") ?? p.flags.get("-t");
	if (repo && title)
		return m.crew_chat_approval_headline_pr_open_repo_title({
			repo: escapeUnseen(repo),
			title: escapeUnseen(clip(title)),
		});
	if (repo) return m.crew_chat_approval_headline_pr_open_repo({ repo: escapeUnseen(repo) });
	if (title) return m.crew_chat_approval_headline_pr_open_title({ title: escapeUnseen(clip(title)) });
	return m.crew_chat_approval_headline_pr_open();
}

function prMerge(args: string[]): string | null {
	const p = parseFlags(args, PR_MERGE_BOOL, { "--repo": true, "-R": true });
	if (!p || p.rest.length !== 1 || !/^\d+$/.test(p.rest[0])) return null;
	return m.crew_chat_approval_headline_pr_merge({ number: p.rest[0] });
}

function rm(args: string[]): string | null {
	let recursive = false;
	const paths: string[] = [];
	for (const a of args) {
		if (/^-[rRf]+$/.test(a)) recursive ||= /[rR]/.test(a);
		else if (a === "--recursive") recursive = true;
		else if (a === "--force") continue;
		else if (a.startsWith("-")) return null;
		else paths.push(a);
	}
	if (!recursive || !paths.length) return null;
	return paths.length === 1
		? m.crew_chat_approval_headline_delete({ path: escapeUnseen(paths[0]) })
		: m.crew_chat_approval_headline_delete_more({ path: escapeUnseen(paths[0]), count: paths.length - 1 });
}

function bash(command: string): string | null {
	const w = shellWords(command);
	if (!w) return null;
	const [bin, sub, verb, ...rest] = w;
	if (bin === "git" && sub === "push") return gitPush(w.slice(2));
	if (bin === "gh" && sub === "pr" && verb === "create") return prCreate(rest);
	if (bin === "gh" && sub === "pr" && verb === "merge") return prMerge(rest);
	if (bin === "rm") return rm(w.slice(1));
	return null;
}

/** The headline of a held call, in the current language, or null when it has none (the card says "Wants to run <tool>"). */
export function approvalHeadline(tool: string, input: unknown): string | null {
	const inp = input && typeof input === "object" ? (input as Record<string, unknown>) : {};
	if (tool === "Bash") return typeof inp.command === "string" ? bash(inp.command) : null;
	if (tool === "Edit" || tool === "MultiEdit" || tool === "Write") {
		const path = typeof inp.file_path === "string" ? inp.file_path.trim() : "";
		if (!path) return null;
		return tool === "Write"
			? m.crew_chat_approval_headline_write({ path: escapeUnseen(path) })
			: m.crew_chat_approval_headline_edit({ path: escapeUnseen(path) });
	}
	if (tool.startsWith("mcp__")) {
		const rest = tool.slice(5);
		const cut = rest.indexOf("__");
		const server = cut < 0 ? "" : rest.slice(0, cut);
		const name = cut < 0 ? "" : rest.slice(cut + 2);
		return server && name
			? m.crew_chat_approval_headline_mcp({ server: escapeUnseen(server), tool: escapeUnseen(name) })
			: null;
	}
	return null;
}
