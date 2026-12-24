// bun run land <add|remove|list|run> …: the land queue of this repo, one pull request at a time.
//
//   bun run land add <pr…> [--front]   queue PRs (idempotent; a blocked PR is tried again; --front puts them next)
//   bun run land remove <pr…>          take PRs out of the queue
//   bun run land list [--json]         the queue with each entry's status and reason
//   bun run land run [--dry-run]       prepare the queue until nothing is left to do, then exit
//
// For each PR, in queue order, `run` reads GitHub and acts (scripts/land-decide.ts):
//   behind or conflicting → merge the base into the branch in a dedicated worktree, resolve only the declared
//     mechanical conflicts (a pt-BR page's `source_sha:` line), push a signed, signed-off commit; anything else is
//     a block naming the files, and the queue moves on;
//   checks running → wait (the next PR waits too: landing it would put this one behind again);
//   red by infrastructure or a cancelled CI job → rerun the failed jobs (bounded); any other red → block;
//   every check green on an up-to-date head → `bun run pr:merge <pr> --dry-run --json`; when it says merge, the PR is
//     `ready`: the line names `bun run pr:merge <pr>` for a maintainer, and the runner keeps polling it. Once merged,
//     the next PR goes (one at a time, so the next is updated on top of it, not tested against a base about to move).
// The queue never merges: `bun run pr:merge` stays the one merge path (AGENTS.md), so an agent can run the queue.
// A blocked or draft PR never stops the queue; it is retried when its head moves.
//
// State lives in ~/.atlas/work/<owner>__<repo>/ (land.json, events.jsonl), written atomically, never in /tmp, so a
// reboot or a killed session loses nothing: `run` again resumes. One runner per repo (land.lock holds its pid).
// Human lines on stdout (`HH:MM:SS MERGED #N`, `BLOCKED #N: why`, `DONE`), one JSON line per event in events.jsonl.
// Prototype of `atlas work land` (#1010); `GH` replaces the gh binary (scripts/gh.ts).
import {
	existsSync,
	mkdirSync,
	readFileSync,
	renameSync,
	writeFileSync,
	appendFileSync,
	unlinkSync,
} from "node:fs";
import { homedir } from "node:os";
import { basename, join, resolve } from "node:path";
import { classify, fetchJobs } from "./ci-lost-runner";
import { ghCommand, ghOut, run } from "./gh";
import {
	type Action,
	type CiRed,
	type Entry,
	type PrFacts,
	englishOf,
	landable,
	nextAction,
	resolveSourceSha,
} from "./land-decide";
import { parseWorktreeList } from "./lib/agent-guard/locks";
import { NO_HAND_EDITS } from "./changelog-lint.ts";

const POLL_MS = Number(process.env.ATLAS_LAND_POLL_MS ?? 60_000);
const ROOT = resolve(import.meta.dir, "..");

const now = () => new Date().toISOString();
const say = (line: string) =>
	console.log(`${new Date().toTimeString().slice(0, 8)} ${line}`);

async function git(cwd: string, ...args: string[]) {
	return run(["git", "-C", cwd, ...args]);
}
async function gitOk(cwd: string, ...args: string[]): Promise<string> {
	const r = await git(cwd, ...args);
	if (r.code !== 0)
		throw new Error(
			`git ${args.slice(0, 2).join(" ")} failed: ${r.err || r.out}`,
		);
	return r.out;
}

// ---------- state ----------

type State = { repo: string; entries: Entry[] };

function stateDir(repo: string): string {
	const base = process.env.ATLAS_WORK_DIR ?? join(homedir(), ".atlas", "work");
	return join(base, repo.replace("/", "__"));
}

function load(repo: string): State {
	const p = join(stateDir(repo), "land.json");
	if (!existsSync(p)) return { repo, entries: [] };
	return JSON.parse(readFileSync(p, "utf8")) as State;
}

/** Written to a sibling file then renamed: a crash mid-write leaves the previous state, never half a file. */
function save(s: State) {
	const dir = stateDir(s.repo);
	mkdirSync(dir, { recursive: true });
	const p = join(dir, "land.json");
	writeFileSync(`${p}.tmp`, `${JSON.stringify(s, null, 2)}\n`);
	renameSync(`${p}.tmp`, p);
}

function event(repo: string, e: Record<string, unknown>) {
	const dir = stateDir(repo);
	mkdirSync(dir, { recursive: true });
	appendFileSync(
		join(dir, "events.jsonl"),
		`${JSON.stringify({ at: now(), ...e })}\n`,
	);
}

/** One runner per repo: the lock names its pid; a lock whose pid is gone is taken over. */
function lock(repo: string): () => void {
	const dir = stateDir(repo);
	mkdirSync(dir, { recursive: true });
	const p = join(dir, "land.lock");
	if (existsSync(p)) {
		const pid = Number(readFileSync(p, "utf8"));
		let alive = false;
		try {
			process.kill(pid, 0);
			alive = true;
		} catch {}
		if (alive && pid !== process.pid)
			throw new Error(`another land runner (pid ${pid}) holds ${p}`);
	}
	writeFileSync(p, String(process.pid));
	return () => {
		try {
			if (readFileSync(p, "utf8") === String(process.pid)) unlinkSync(p);
		} catch {}
	};
}

// ---------- GitHub ----------

export type View = {
	number: number;
	state: PrFacts["state"];
	isDraft: boolean;
	mergeable: PrFacts["mergeable"];
	headRefName: string;
	headRefOid: string;
	baseRefName: string;
	headRepositoryOwner: { login: string } | null;
};

/** One PR as the queue read it: the facts it decides on, and the view it updates the branch from. */
type Read = { f: PrFacts; v: View };

async function facts(repo: string, pr: number): Promise<Read> {
	const v: View = JSON.parse(
		await ghOut(
			"pr",
			"view",
			String(pr),
			"--json",
			"number,state,isDraft,mergeable,headRefName,headRefOid,baseRefName,headRepositoryOwner",
		),
	);
	const behindBy =
		v.state === "OPEN"
			? Number(
					await ghOut(
						"api",
						`repos/${repo}/compare/${v.baseRefName}...${v.headRefOid}`,
						"--jq",
						".behind_by",
					),
				)
			: 0;
	// `gh pr checks` exits non-zero while checks fail or run; its JSON is still on stdout.
	const r = await run([
		...ghCommand(),
		"pr",
		"checks",
		String(pr),
		"--json",
		"name,bucket",
	]);
	const checks = r.out.startsWith("[") ? JSON.parse(r.out) : [];
	return {
		f: {
			number: v.number,
			state: v.state,
			isDraft: v.isDraft,
			mergeable: v.mergeable,
			behindBy,
			headSha: v.headRefOid,
			checks,
		},
		v,
	};
}

/** The latest CI run of the head, and why it is red when it is. */
async function ciRed(
	repo: string,
	sha: string,
): Promise<{ red: CiRed; runId?: number }> {
	const runs: {
		id: number;
		attempt: number;
		status: string;
		conclusion: string | null;
	}[] = JSON.parse(
		await ghOut(
			"api",
			`repos/${repo}/actions/workflows/ci.yml/runs?head_sha=${sha}&per_page=10`,
			"--jq",
			"[.workflow_runs[] | {id, attempt: .run_attempt, status, conclusion}]",
		),
	);
	const last = runs[0];
	if (!last || last.status !== "completed" || last.conclusion === "success")
		return { red: null, runId: last?.id };
	const c = classify(await fetchJobs(repo, last.id, last.attempt));
	return {
		red: { infra: c.infra, real: c.real, cancelled: c.cancelled },
		runId: last.id,
	};
}

// ---------- updating a branch ----------

/** The lock of the merge worktree, which stays between runs: Atlas's own, so agents and cleanups leave it. */
const LAND_LOCK = "owner=app:atlas land queue";

/** The worktree the queue merges in: next to this checkout, never the checkout itself (other agents work there). */
async function landTree(root: string): Promise<string> {
	const dir = resolve(root, "..", `${basename(root)}-land`);
	if (existsSync(join(dir, ".git"))) return dir;
	// A directory removed by hand, or by a run that died, leaves git's locked record: only the queue's own lock is released.
	const stale = parseWorktreeList(
		await gitOk(root, "worktree", "list", "--porcelain"),
		false,
	).find((w) => w.lock === LAND_LOCK && basename(w.path) === basename(dir));
	if (stale) {
		await gitOk(root, "worktree", "unlock", stale.path);
		await gitOk(root, "worktree", "prune");
	}
	await gitOk(
		root,
		...["worktree", "add", "--lock", "--reason", LAND_LOCK],
		...["--detach", dir, "origin/main"],
	);
	return dir;
}

/** Merges the base into the PR's branch and pushes. Returns null when pushed, or why it could not. */
export async function update(v: View, root = ROOT): Promise<string | null> {
	if (
		v.headRepositoryOwner &&
		v.headRepositoryOwner.login !==
			(await ghOut("repo", "view", "--json", "owner", "-q", ".owner.login"))
	)
		return "a fork's branch: its owner merges the base";
	const wt = await landTree(root);
	await git(wt, "merge", "--abort");
	await gitOk(wt, "fetch", "--quiet", "origin", v.baseRefName, v.headRefName);
	await gitOk(wt, "checkout", "--quiet", "--detach", `origin/${v.headRefName}`);
	await gitOk(wt, "reset", "--quiet", "--hard", `origin/${v.headRefName}`);
	const m = await git(
		wt,
		"merge",
		// The worktree is on a detached head: without -m the subject would say "into HEAD".
		"-m",
		`Merge origin/${v.baseRefName} into ${v.headRefName}`,
		"--signoff",
		`origin/${v.baseRefName}`,
	);
	if (m.code !== 0) {
		const files = (await gitOk(wt, "diff", "--name-only", "--diff-filter=U"))
			.split("\n")
			.filter(Boolean);
		const left: string[] = [];
		for (const f of files) {
			const en = englishOf(f);
			const fixed = en
				? resolveSourceSha(
						readFileSync(join(wt, f), "utf8"),
						await gitOk(wt, "hash-object", en),
					)
				: null;
			if (fixed === null) left.push(f);
			else {
				writeFileSync(join(wt, f), fixed);
				await gitOk(wt, "add", f);
			}
		}
		if (left.length) {
			await git(wt, "merge", "--abort");
			const notes = left.includes("CHANGELOG.md") ? ` (${NO_HAND_EDITS})` : "";
			return `conflicts to resolve by hand: ${left.join(", ")}${notes}`;
		}
		await gitOk(wt, "commit", "--no-edit", "--signoff");
	}
	const lint = await run([
		"bun",
		join(wt, "scripts", "changelog-lint.ts"),
		join(wt, "CHANGELOG.md"),
	]);
	if (lint.code !== 0)
		return `the merge breaks CHANGELOG.md: ${lint.out || lint.err}`;
	const push = await git(
		wt,
		"push",
		"--quiet",
		"origin",
		`HEAD:refs/heads/${v.headRefName}`,
	);
	if (push.code !== 0)
		return `push refused (someone pushed meanwhile; next round retries): ${push.err}`;
	return null;
}

// ---------- the loop ----------

async function step(s: State, dry: boolean): Promise<"busy" | "idle"> {
	const heads = new Map<number, string>();
	const views = new Map<number, Read>();
	for (const e of s.entries.filter(
		(e) =>
			e.status === "queued" || e.status === "blocked" || e.status === "ready",
	)) {
		const x = await facts(s.repo, e.pr);
		views.set(e.pr, x);
		heads.set(e.pr, x.f.headSha);
	}
	for (const e of landable(s.entries, heads)) {
		const x = views.get(e.pr)!;
		if (e.head !== x.f.headSha) e.reruns = 0;
		const needCi = x.f.checks.some(
			(c) => c.bucket === "fail" || c.bucket === "cancel",
		);
		const ci = needCi ? await ciRed(s.repo, x.f.headSha) : { red: null };
		const a: Action = nextAction(x.f, ci.red, e.reruns);
		// One event per change, not one per poll: a PR waiting for its merge stays `ready` for many rounds.
		const mark = (status: Entry["status"], reason: string) => {
			const changed =
				e.status !== status || e.reason !== reason || e.head !== x.f.headSha;
			Object.assign(e, { status, reason, head: x.f.headSha });
			if (changed)
				event(s.repo, { pr: e.pr, status, reason, head: x.f.headSha });
		};
		if (dry) {
			say(`#${e.pr}: ${a.kind} (${a.why})`);
			continue;
		}
		switch (a.kind) {
			case "done":
				mark("merged", a.why);
				say(`MERGED #${e.pr}`);
				continue;
			case "drop":
				mark("dropped", a.why);
				say(`DROPPED #${e.pr}: ${a.why}`);
				continue;
			case "skip":
			case "block":
				if (e.status !== "blocked" || e.reason !== a.why)
					say(`BLOCKED #${e.pr}: ${a.why}`);
				mark("blocked", a.why);
				continue;
			case "update": {
				say(`#${e.pr}: updating (${a.why})`);
				const why = await update(x.v);
				if (why) {
					mark("blocked", why);
					say(`BLOCKED #${e.pr}: ${why}`);
					continue;
				}
				mark("queued", "updated; waiting for checks");
				return "busy";
			}
			case "wait":
				if (e.reason !== a.why) say(`#${e.pr}: ${a.why}`);
				Object.assign(e, {
					status: "queued",
					reason: a.why,
					head: x.f.headSha,
				});
				return "busy";
			case "rerun": {
				const r = await run([
					...ghCommand(),
					"run",
					"rerun",
					String(ci.runId),
					"--failed",
				]);
				e.reruns += 1;
				mark("queued", `rerun ${e.reruns}: ${a.why}`);
				say(
					`#${e.pr}: rerun ${e.reruns} of the failed jobs (${a.why})${r.code ? `: ${r.err}` : ""}`,
				);
				return "busy";
			}
			case "merge": {
				const d = await run([
					"bun",
					join(ROOT, "scripts", "pr-merge.ts"),
					String(e.pr),
					"--dry-run",
					"--json",
				]);
				const verdict = d.out.startsWith("{")
					? JSON.parse(d.out)
					: { decision: "refuse", reasons: [d.err || d.out] };
				if (verdict.decision !== "merge") {
					const why = `pr:merge refuses: ${verdict.reasons.join("; ")}`;
					mark("blocked", why);
					say(`BLOCKED #${e.pr}: ${why}`);
					continue;
				}
				if (e.status !== "ready")
					say(`READY #${e.pr}: a maintainer runs \`bun run pr:merge ${e.pr}\``);
				mark(
					"ready",
					"green and up to date; waiting for a maintainer to merge",
				);
				return "busy";
			}
		}
	}
	return "idle";
}

function usage(msg: string): never {
	console.error(
		`land: ${msg}\nusage: bun run land add <pr…> [--front] | remove <pr…> | list [--json] | run [--dry-run]`,
	);
	process.exit(2);
}

if (import.meta.main) await main();

async function main() {
	const [cmd, ...rest] = process.argv.slice(2);
	const flags = new Set(rest.filter((a) => a.startsWith("--")));
	const prs = rest
		.filter((a) => /^#?\d+$/.test(a))
		.map((a) => Number(a.replace("#", "")));
	const repo = await ghOut(
		"repo",
		"view",
		"--json",
		"nameWithOwner",
		"-q",
		".nameWithOwner",
	);
	const s = load(repo);

	if (cmd === "add") {
		if (!prs.length) usage("which pull requests?");
		// Adding a blocked PR again asks for a new try (its head may not have moved: a fix in the queue itself, a
		// conflict resolved some other way); queued and ready ones are already in play.
		const live: Entry["status"][] = ["queued", "ready"];
		const fresh = prs.filter(
			(p) => !s.entries.some((e) => e.pr === p && live.includes(e.status)),
		);
		const items: Entry[] = fresh.map((pr) => ({
			pr,
			status: "queued",
			reruns: 0,
			added: now(),
		}));
		s.entries = s.entries.filter((e) => !fresh.includes(e.pr));
		s.entries = flags.has("--front")
			? [...items, ...s.entries]
			: [...s.entries, ...items];
		save(s);
		for (const p of fresh) event(repo, { pr: p, status: "queued" });
		console.log(
			`queued: ${fresh.map((p) => `#${p}`).join(" ") || "nothing new"}`,
		);
	} else if (cmd === "remove") {
		s.entries = s.entries.filter((e) => !prs.includes(e.pr));
		save(s);
		for (const p of prs) event(repo, { pr: p, status: "removed" });
	} else if (cmd === "list") {
		if (flags.has("--json")) console.log(JSON.stringify(s, null, 2));
		else
			for (const e of s.entries)
				console.log(`#${e.pr}\t${e.status}\t${e.reason ?? ""}`);
	} else if (cmd === "run") {
		const release = lock(repo);
		process.on("SIGINT", () => (release(), process.exit(130)));
		process.on("SIGTERM", () => (release(), process.exit(143)));
		try {
			for (;;) {
				const r = await step(s, flags.has("--dry-run"));
				save(s);
				if (r === "idle" || flags.has("--dry-run")) break;
				await Bun.sleep(POLL_MS);
			}
			const left = s.entries.filter((e) => e.status === "blocked");
			say(
				`DONE${left.length ? `; blocked: ${left.map((e) => `#${e.pr} (${e.reason})`).join(", ")}` : ""}`,
			);
		} finally {
			release();
		}
	} else usage(cmd ? `unknown command ${cmd}` : "which command?");
}
