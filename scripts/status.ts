// bun run status [--json] [--all | --mine]
// Every worktree of this clone and every open pull request, read live from git, the OS and GitHub: nothing is stored.
// A row says what is uncommitted or unpushed, how far behind main, whether main merges cleanly and whether its content
// is already there (also after a squash), the pull request and the CI of exactly its head, who holds the worktree, the
// disk of its target/, and ONE next command (scripts/status-decide.ts).
// --mine: the worktrees locked by this session (or by you) and your pull requests without one.
// Exit 0: nothing waits on a person. 1: something does (`needsPerson`). 2: usage, or something could not be read
// (`errors`), so "nothing" is not known.
import { join } from "node:path";
import { clean, endOf, jobLog, parseLog } from "./ci-fails";
import { AGGREGATE, classify, failed, failureMessages } from "./ci-lost-runner";
import { ghCommand } from "./gh";
import { againstMain, diskBytes, gb, git, gitOk, mine, processCwds, sh, unpushedCount, within, worktrees, type Worktree } from "./lib/worktrees";
import { type Ci, decideNext, type Facts, type Next } from "./status-decide";

const REPO = "{owner}/{repo}"; // gh api fills it from the checkout it runs in

/** A check as `gh pr list --json statusCheckRollup` and `gh run view --json jobs` report it. */
interface Check {
	name?: string;
	context?: string;
	status?: string;
	conclusion?: string;
	/** StatusContext (not an Actions job). */
	state?: string;
	detailsUrl?: string;
	databaseId?: number;
	startedAt?: string;
}

interface Pr {
	number: number;
	url: string;
	headRefName: string;
	headRefOid: string;
	isDraft: boolean;
	mergeable: "MERGEABLE" | "CONFLICTING" | "UNKNOWN";
	author?: { login: string };
	isCrossRepository?: boolean;
	statusCheckRollup: Check[] | null;
}

export type Row = Omit<Facts, "worktree"> &
	Next & {
		head: string;
		worktree?: NonNullable<Facts["worktree"]> & { targetBytes: number | null };
		pr?: Facts["pr"] & { url: string; head: string };
	};

export interface Status {
	base: { ref: string; sha: string | null; fetched: boolean };
	rows: Row[];
	errors: string[];
}

const aggregate = (name: string) => name === AGGREGATE || name.startsWith(`${AGGREGATE} (`);
/** A conclusion in the REST spelling, whichever API said it; `null` while the check runs. */
function conclusionOf(c: Check): string | null {
	if (c.state !== undefined) return c.state === "PENDING" || c.state === "EXPECTED" ? null : c.state === "SUCCESS" ? "success" : "failure";
	return c.status && c.status.toUpperCase() !== "COMPLETED" ? null : (c.conclusion ?? "").toLowerCase() || null;
}

/** The first line of a job's log that says what broke. */
function firstError(log: string): string {
	const [f] = parseLog(log);
	if (f) return `[${f.kind}] ${f.file ? `${f.file} ` : ""}${f.name}`;
	// A check's own verdict line, or the annotation GitHub prints; else the last thing the step said.
	const marked = clean(log).find((l) => /^(FAIL |✗ |error: |##\[error\](?!Process completed with exit code))/.test(l));
	return (marked ?? endOf(log).filter((l) => !l.startsWith("##[")).at(-1) ?? "").replace("##[error]", "").trim();
}

/** The CI of one head from its checks. Reads annotations and one log only when something failed. */
async function ciOf(head: string, checks: Check[], errors: string[], runId?: number): Promise<Ci> {
	const jobs = checks.map((c) => ({ c, name: c.name ?? c.context ?? "?", conclusion: conclusionOf(c) }));
	const own = jobs.filter((j) => !aggregate(j.name));
	const pending = own.filter((j) => j.conclusion === null).map((j) => j.name);
	const started = jobs.map((j) => Date.parse(j.c.startedAt ?? "")).filter((t) => t > 0);
	const partial = jobs.some((j) => j.name === `${AGGREGATE} (macOS left out)`) && !jobs.some((j) => j.name === AGGREGATE);
	const run = runId ?? (Number(jobs.map((j) => /\/runs\/(\d+)/.exec(j.c.detailsUrl ?? "")?.[1]).find(Boolean)) || undefined);
	const ci: Ci = {
		state: "green",
		head,
		pending,
		done: own.length - pending.length,
		total: own.length,
		...(run ? { runId: run } : {}),
		...(partial ? { partial } : {}),
		...(pending.length && started.length ? { minutes: Math.round((Date.now() - Math.min(...started)) / 60_000) } : {}),
	};
	const bad = own.filter((j) => failed(j.conclusion) || j.conclusion === "cancelled" || j.conclusion === "action_required");
	const aggregateRed = jobs.filter((j) => aggregate(j.name) && (failed(j.conclusion) || j.conclusion === "cancelled"));
	if (!bad.length && !aggregateRed.length) return { ...ci, state: jobs.length === 0 ? "none" : pending.length ? "running" : "green" };
	// The aggregate job alone is red when a job it needs was never reported: name it.
	const judged = bad.length ? bad : aggregateRed;
	const ended = await Promise.all(
		judged.map(async (j) => {
			const id = j.c.databaseId ?? Number(/\/job\/(\d+)/.exec(j.c.detailsUrl ?? "")?.[1] ?? 0);
			let failures: string[] = [];
			if (id) failures = await failureMessages(REPO, id).catch((e: Error) => (errors.push(`annotations of ${j.name}: ${e.message}`), []));
			return { id, name: j.name, conclusion: j.conclusion, failures };
		}),
	);
	// `classify` skips the aggregate by name, so it is judged here under another one.
	const c = classify(ended.map((j) => ({ ...j, name: aggregate(j.name) ? `aggregate ${j.name}` : j.name })));
	const real = ended.find((j) => c.real.includes(j.name) || c.real.includes(`aggregate ${j.name}`));
	if (!real) return { ...ci, state: c.infra.length ? "lost" : "cancelled", job: [...c.infra, ...c.cancelled].join(", ") };
	let line = real.failures.find((m) => !/^Process completed with exit code/.test(m))?.split("\n")[0];
	if (real.id) {
		try {
			line = firstError(await jobLog(REPO, real.id)) || line;
		} catch (e) {
			errors.push(`log of ${real.name}: ${(e as Error).message}`);
		}
	}
	return { ...ci, state: "red", job: real.name, ...(line ? { line: line.slice(0, 300) } : {}) };
}

/** JSON from gh, or `undefined` with the reason recorded: a list that could not be read is not an empty one. */
async function ghJson<T>(errors: string[], ...args: string[]): Promise<T | undefined> {
	const r = await sh([...ghCommand(), ...args], { timeout: 30_000 });
	if (r.code === 0) {
		try {
			return JSON.parse(r.out) as T;
		} catch {
			errors.push(`gh ${args.slice(0, 2).join(" ")}: not JSON: ${r.out.slice(0, 120)}`);
			return undefined;
		}
	}
	errors.push(`gh ${args.slice(0, 2).join(" ")}: ${r.err.split("\n")[0] || `exit ${r.code}`}`);
	return undefined;
}

export async function status(cwd: string, opts: { mine?: boolean; env?: Record<string, string | undefined> } = {}): Promise<Status> {
	const env = opts.env ?? process.env;
	const errors: string[] = [];
	const fields = "number,url,headRefName,headRefOid,isDraft,mergeable,author,isCrossRepository,statusCheckRollup";
	const [fetch, open, merged, me, procs, trees] = await Promise.all([
		sh(["git", "-C", cwd, "fetch", "--quiet", "--prune", "origin"], { timeout: 20_000, env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } }),
		ghJson<Pr[]>(errors, "pr", "list", "--state", "open", "--limit", "100", "--json", fields),
		ghJson<{ headRefName: string; headRefOid: string }[]>(errors, "pr", "list", "--state", "merged", "--limit", "100", "--json", "headRefName,headRefOid"),
		opts.mine ? sh([...ghCommand(), "api", "user", "--jq", ".login"], { timeout: 15_000 }) : undefined,
		processCwds(),
		worktrees(cwd),
	]);
	if (fetch.code !== 0) errors.push(`git fetch: ${fetch.err.split("\n")[0] || `exit ${fetch.code}`} (origin/main and pushed work are as of the last fetch)`);
	if (me && me.code !== 0) errors.push(`gh api user: ${me.err.split("\n")[0]}`);
	if (typeof procs === "string") errors.push(`processes: ${procs}`);
	const sha = await git(cwd, "rev-parse", "--verify", "-q", "origin/main");
	if (sha.code !== 0) errors.push("no origin/main: nothing can be compared with main");
	const blind = open === undefined;

	const prFacts = async (pr: Pr) => ({
		pr: { number: pr.number, url: pr.url, head: pr.headRefOid, isDraft: pr.isDraft, mergeable: pr.mergeable },
		ci: await ciOf(pr.headRefOid, pr.statusCheckRollup ?? [], errors),
	});

	/** The CI of a head with no open pull request: the newest CI run of that commit. */
	const runCi = async (head: string): Promise<Ci | undefined> => {
		const runs = await ghJson<{ databaseId: number }[]>(errors, "run", "list", "--workflow", "CI", "--commit", head, "--limit", "1", "--json", "databaseId");
		if (!runs) return undefined;
		const run = runs[0];
		if (!run) return { state: "none", head, pending: [], done: 0, total: 0 };
		const view = await ghJson<{ jobs: Check[] }>(errors, "run", "view", String(run.databaseId), "--json", "jobs");
		return view && ciOf(head, view.jobs, errors, run.databaseId);
	};

	const read = async (where: string, what: () => Promise<Partial<Row>>): Promise<Partial<Row>> =>
		what().catch((e: Error) => (errors.push(`${where}: ${e.message}`), {}));

	const rowOf = async (t: Worktree): Promise<Row | undefined> => {
		const pr = t.branch ? open?.find((p) => !p.isCrossRepository && p.headRefName === t.branch) : undefined;
		const isMine = mine(t.lock, env);
		if (opts.mine && !isMine) return undefined;
		let dirty: number | null = null;
		let unpushed: number | null = null;
		let targetBytes: number | null = null;
		const facts: Partial<Row> = {};
		await Promise.all([
			read(t.path, async () => {
				const out = await gitOk(t.path, "status", "--porcelain=v2");
				dirty = out ? out.split("\n").length : 0;
				unpushed = await unpushedCount(t.path, "HEAD");
				return {};
			}),
			read(t.path, async () => {
				const m = await againstMain(t.path, t.head);
				// A squash whose lines main has changed again no longer merges to main's tree; the merged pull request of
				// exactly this head still says it landed.
				if (m.onMain === "no" && merged?.some((p) => p.headRefName === t.branch && p.headRefOid === t.head)) return Object.assign(facts, { behind: m.behind, conflicts: [], onMain: "yes" });
				return Object.assign(facts, { behind: m.behind, conflicts: m.conflicts, onMain: m.onMain });
			}),
			(async () => {
				// Left unknown (`null`) when du could not finish; not a fact the next command uses.
				const bytes = await diskBytes(join(t.path, "target"));
				if (typeof bytes === "number") targetBytes = bytes;
				else if (/No such file/.test(bytes)) targetBytes = 0;
			})(),
			pr ? prFacts(pr).then((p) => void Object.assign(facts, p)) : undefined,
		]);
		// The main checkout, branches without commits of their own and heads GitHub never saw have no CI to ask about.
		if (!pr && !t.main && t.branch && facts.onMain === "no" && unpushed === 0) facts.ci = await runCi(t.head);
		const worktree = {
			path: t.path,
			main: t.main,
			...(t.lock === undefined ? {} : { lock: t.lock }),
			mine: isMine,
			// `bun run`, which started this command, is not a holder either.
			processes: typeof procs === "string" ? null : procs.filter((p) => p.pid !== process.ppid && within(t.path, p.cwd)).length,
			dirty,
			unpushed,
			targetBytes,
		};
		const all = { behind: null, conflicts: null, onMain: null, ...facts, ...(t.branch ? { branch: t.branch } : {}), worktree, blind };
		return { ...all, head: t.head, ...decideNext(all) };
	};

	const local = new Set(trees.map((t) => t.branch));
	const prRow = async (pr: Pr): Promise<Row> => {
		const facts: Partial<Row> = await prFacts(pr);
		if (!pr.isCrossRepository)
			await read(`#${pr.number}`, async () => {
				const m = await againstMain(cwd, pr.headRefOid);
				return Object.assign(facts, { behind: m.behind, conflicts: m.conflicts, onMain: m.onMain });
			});
		const all = { behind: null, conflicts: null, onMain: null, ...facts, branch: pr.headRefName, blind };
		return { ...all, head: pr.headRefOid, ...decideNext(all) };
	};

	const rows = await Promise.all([
		...trees.map(rowOf),
		...(open ?? [])
			.filter((p) => (p.isCrossRepository || !local.has(p.headRefName)) && (!opts.mine || p.author?.login === me?.out))
			.map(prRow),
	]);
	return {
		base: { ref: "origin/main", sha: sha.out || null, fetched: fetch.code === 0 },
		rows: rows.filter((r): r is Row => r !== undefined),
		errors,
	};
}

export const exitCode = (s: Status): 0 | 1 | 2 => (s.rows.some((r) => r.needsPerson) ? 1 : s.errors.length ? 2 : 0);

export function render(s: Status): string {
	const out: string[] = [];
	for (const r of s.rows) {
		const w = r.worktree;
		out.push(`${r.needsPerson ? "!" : " "} ${r.branch ?? `detached ${r.head.slice(0, 9)}`}${r.pr ? `  #${r.pr.number}${r.pr.isDraft ? " draft" : ""}` : ""}${w ? `  ${w.path}` : "  (no worktree)"}`);
		const facts: string[] = [];
		const n = (v: number | null, word: string) => (v === null ? `${word}: unknown` : v ? `${v} ${word}` : "");
		if (w) facts.push(n(w.dirty, "uncommitted"), n(w.unpushed, "unpushed"));
		facts.push(r.behind === null ? "" : n(r.behind, "behind"));
		if (r.conflicts?.length) facts.push(`conflicts with main (${r.conflicts.length} file(s))`);
		if (r.onMain === "yes") facts.push("content is on main");
		if (w && !w.main) {
			const session = /^owner=session:(\w{8})\S*(.*)/.exec(w.lock ?? "");
			const holder = w.lock === undefined ? "not locked" : w.mine ? "held by you" : session ? `held by session ${session[1]}${session[2]}` : `locked: ${w.lock || "no reason given"}`;
			facts.push(`${holder}${w.processes ? `, ${w.processes} process(es) inside` : ""}`);
		}
		if (w && w.targetBytes !== 0) facts.push(`target ${w.targetBytes === null ? "unknown" : gb(w.targetBytes)}`);
		if (facts.some(Boolean)) out.push(`    ${facts.filter(Boolean).join(" · ")}`);
		const ci = r.ci;
		if (ci && ci.state !== "none") {
			const of = ci.head === r.head ? "" : ` of the pushed head ${ci.head.slice(0, 9)}`;
			const detail =
				ci.state === "running" ? ` ${ci.done}/${ci.total}${ci.minutes ? `, ${ci.minutes} min` : ""}, left: ${ci.pending.join(", ")}`
				: ci.state === "red" ? ` in ${ci.job}${ci.line ? `: ${ci.line}` : ""}${ci.pending.length ? ` (${ci.pending.length} still running)` : ""}`
				: ci.state === "green" ? `${ci.partial ? " (macOS left out)" : ""}`
				: ` (${ci.job})`;
			out.push(`    CI${of}: ${ci.state === "lost" ? "lost runner" : ci.state}${detail}`);
		}
		out.push(`    ${r.next ? `next: ${r.next}` : "nothing to do"}${r.why ? `   # ${r.why}` : ""}`);
	}
	for (const e of s.errors) out.push(`✗ could not read: ${e}`);
	const waiting = s.rows.filter((r) => r.needsPerson).length;
	out.push(`${s.rows.length} row(s), ${waiting} need a person (!)${s.errors.length ? `, ${s.errors.length} thing(s) unread` : ""}`);
	return out.join("\n");
}

if (import.meta.main) {
	const args = process.argv.slice(2);
	const unknown = args.filter((a) => !["--json", "--all", "--mine"].includes(a));
	if (unknown.length || (args.includes("--all") && args.includes("--mine"))) {
		console.error("usage: bun run status [--json] [--all | --mine]");
		process.exit(2);
	}
	try {
		const s = await status(process.cwd(), { mine: args.includes("--mine") });
		console.log(args.includes("--json") ? JSON.stringify(s, null, 2) : render(s));
		process.exit(exitCode(s));
	} catch (e) {
		console.error(`✗ ${(e as Error).message}`);
		process.exit(2);
	}
}
