/**
 * Owns: "commit, push, open a pull request" as one action: what it will do, each step's result, and the rule that it
 * never commits to the default or a protected branch. A step that fails leaves the earlier ones done; running again
 * reads the repository afresh and does only what is left. Plain TypeScript over a runner, so tests use real git.
 */
import { proposeName } from "#lib/branchName.ts";
import { parseDefaultBranch, parseRemotes, type Out, type Run } from "#lib/repoState.ts";

export type Step = "branch" | "commit" | "push" | "pr";

export interface ShipFacts {
	/** Empty on a detached HEAD. */
	branch: string;
	/** Where the pull request goes. */
	base: string;
	remote: string;
	/** What the commit takes: the staged files, or every change when nothing is staged. */
	files: number;
	all: boolean;
	/** A new branch is made first: `branch` is not one to commit to. */
	needsBranch: boolean;
}

export interface Done {
	step: Step;
	ok: boolean;
	/** The pull request's address, or what the command said when it failed. */
	detail?: string;
}

const said = (r: Out) => (r.stderr || r.stdout).trim();

/** GitHub's word on a branch: classic protection or a ruleset. Unknown (no `gh`, not GitHub) is not a yes. */
async function protectedOnGitHub(run: Run, branch: string): Promise<boolean> {
	const ask = async (path: string, jq: string) =>
		(
			await run(["gh", "api", `repos/{owner}/{repo}/${path}`, "--jq", jq]).catch(() => undefined)
		)?.stdout.trim();
	const name = encodeURIComponent(branch);
	if ((await ask(`branches/${name}`, ".protected")) === "true") return true;
	return Number(await ask(`rules/branches/${name}`, 'map(select(.type == "pull_request")) | length')) > 0;
}

/** `null`: the folder has nowhere to push to. `known` keeps GitHub's answers, for a view that reads often. */
export async function shipFacts(run: Run, known = new Map<string, boolean>()): Promise<ShipFacts | null> {
	const [branchOut, remotesOut, headOut, statusOut] = await Promise.all([
		run(["git", "branch", "--show-current"]),
		run(["git", "remote", "-v"]),
		run(["git", "symbolic-ref", "--short", "refs/remotes/origin/HEAD"]),
		run(["git", "status", "--porcelain=v1", "-z", "--untracked-files=all"]),
	]);
	const remotes = parseRemotes(remotesOut.stdout);
	const remote = (remotes.find((r) => r.name === "origin") ?? remotes[0])?.name;
	if (!remote) return null;
	const branch = branchOut.stdout.trim();
	const base = (headOut.code === 0 && parseDefaultBranch(headOut.stdout)) || "main";
	// `XY path`, NUL separated; a rename is followed by the name it had.
	const parts = statusOut.stdout.split("\0");
	let staged = 0;
	let changed = 0;
	for (let i = 0; i < parts.length; i++) {
		const x = parts[i]![0];
		if (!x) continue;
		changed++;
		if (x !== " " && x !== "?") staged++;
		if (x === "R" || x === "C") i++;
	}
	let needsBranch = !branch || branch === base || branch === "main" || branch === "master";
	if (!needsBranch) {
		needsBranch = known.get(branch) ?? (await protectedOnGitHub(run, branch));
		known.set(branch, needsBranch);
	}
	return { branch, base, remote, files: staged || changed, all: !staged, needsBranch };
}

export const stepsOf = (f: ShipFacts): Step[] => [
	...(f.needsBranch ? (["branch"] as const) : []),
	...(f.files ? (["commit"] as const) : []),
	"push",
	"pr",
];

/**
 * Run what `shipFacts` says is left. `message` is asked only when there is something to commit (empty: nothing is
 * done). Where a branch is needed and `newBranch` is empty, it is named after the message. Stops at the first failure.
 */
export async function ship(
	run: Run,
	f: ShipFacts,
	newBranch: string,
	message: () => Promise<string>,
	step: (done: Done) => void,
): Promise<boolean> {
	const git = async (s: Step, args: string[]) => {
		const r = await run(["git", ...args]);
		if (r.code !== 0) throw { step: s, detail: said(r) };
	};
	let branch = f.branch;
	let current: Step = "commit";
	try {
		// Before any step: a message that cannot be had leaves the repository untouched.
		const text = f.files ? await message() : "";
		if (f.files && !text) throw { step: "commit", detail: "" };
		if (f.needsBranch) {
			current = "branch";
			// Git refuses a name it has: the protected branch itself can never be "created".
			branch = newBranch || proposeName(text);
			await git("branch", ["switch", "--create", branch]);
			step({ step: "branch", ok: true });
		}
		if (f.files) {
			current = "commit";
			if (f.all) await git("commit", ["add", "-A"]);
			await git("commit", ["commit", "-m", text]);
			step({ step: "commit", ok: true });
		}
		current = "push";
		await git("push", ["push", "--set-upstream", f.remote, branch]);
		step({ step: "push", ok: true });
		current = "pr";
		const seen = await run(["gh", "pr", "view", branch, "--json", "url,state"]);
		const open = seen.code === 0 ? (JSON.parse(seen.stdout) as { url: string; state: string }) : undefined;
		if (open?.state === "OPEN") {
			step({ step: "pr", ok: true, detail: open.url });
			return true;
		}
		const made = await run(["gh", "pr", "create", "--base", f.base, "--head", branch, "--fill"]);
		if (made.code !== 0) throw { step: "pr", detail: said(made) };
		step({ step: "pr", ok: true, detail: made.stdout.trim().split("\n").at(-1) });
		return true;
	} catch (e) {
		const failed = e as { detail?: string; message?: string };
		step({ step: current, ok: false, detail: failed.detail ?? failed.message ?? String(e) });
		return false;
	}
}
