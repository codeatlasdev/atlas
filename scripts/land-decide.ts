// The decisions behind `bun run land` (scripts/land.ts): pure, so every case is a table row in land-decide.test.ts.
// The queue lands one pull request at a time through `bun run pr:merge` (the one merge path, AGENTS.md); these
// functions only say what to do next with each PR, given what GitHub reports about it.

/** One check of the PR's head, as `gh pr checks --json name,bucket` reports it. */
export type Check = {
	name: string;
	bucket: "pass" | "fail" | "pending" | "skipping" | "cancel";
};

/** What the queue reads about one PR before deciding. */
export type PrFacts = {
	number: number;
	state: "OPEN" | "CLOSED" | "MERGED";
	isDraft: boolean;
	/** GitHub's mergeability: UNKNOWN right after a push, until GitHub computes it. */
	mergeable: "MERGEABLE" | "CONFLICTING" | "UNKNOWN";
	/** Commits of the base the head does not have (`compare base...head` .behind_by). */
	behindBy: number;
	headSha: string;
	checks: Check[];
};

/** Why the CI run of the head is red, from scripts/ci-lost-runner.ts `classify`. Null while it is not red. */
export type CiRed = {
	infra: string[];
	real: string[];
	cancelled: string[];
} | null;

export type Action =
	| { kind: "done"; why: string }
	| { kind: "drop"; why: string }
	| { kind: "skip"; why: string }
	| { kind: "block"; why: string }
	| { kind: "update"; why: string }
	| { kind: "wait"; why: string }
	| { kind: "rerun"; why: string }
	| { kind: "merge"; why: string };

/** Reruns of one head before a red that only infrastructure caused is reported as a block. */
export const MAX_RERUNS = 2;
/** The aggregate job (ci.yml `CI`): red whenever a job it needs is red, so it says nothing of its own. */
const AGGREGATE = "CI";

/**
 * What to do with one PR now. Order matters: a PR that is behind or conflicting is updated before its checks are
 * read (checks of a stale head say nothing about what would land); red is judged only on an up-to-date head.
 */
export function nextAction(f: PrFacts, ci: CiRed | null, reruns: number): Action {
	if (f.state === "MERGED") return { kind: "done", why: "merged" };
	if (f.state === "CLOSED")
		return { kind: "drop", why: "closed without merging" };
	if (f.isDraft)
		return {
			kind: "skip",
			why: "draft: mark it ready (`gh pr ready`) to land it",
		};
	if (f.behindBy > 0 || f.mergeable === "CONFLICTING")
		return {
			kind: "update",
			why:
				f.mergeable === "CONFLICTING"
					? "conflicts with the base"
					: `${f.behindBy} commit(s) behind the base`,
		};
	if (f.mergeable === "UNKNOWN")
		return { kind: "wait", why: "GitHub is still computing mergeability" };
	if (f.checks.length === 0)
		return { kind: "wait", why: "no checks reported for the head yet" };
	const pending = f.checks
		.filter((c) => c.bucket === "pending")
		.map((c) => c.name);
	if (pending.length)
		return { kind: "wait", why: `running: ${pending.join(", ")}` };
	const red = f.checks.filter(
		(c) =>
			(c.bucket === "fail" || c.bucket === "cancel") && c.name !== AGGREGATE,
	);
	const aggregateRed = f.checks.some(
		(c) =>
			c.name === AGGREGATE && (c.bucket === "fail" || c.bucket === "cancel"),
	);
	if (red.length === 0 && !aggregateRed)
		return { kind: "merge", why: "every check passed on an up-to-date head" };
	if (ci?.real.length)
		return { kind: "block", why: `red: ${ci.real.join(", ")}` };
	const names = red.map((c) => c.name);
	// A red that is not CI's own (another workflow's check) is the PR's to fix: never rerun it blindly.
	const ciJobs = new Set([...(ci?.infra ?? []), ...(ci?.cancelled ?? [])]);
	const outsideCi = names.filter((n) => !ciJobs.has(n));
	if (outsideCi.length && ci)
		return { kind: "block", why: `red outside CI: ${outsideCi.join(", ")}` };
	if (!ci)
		return { kind: "block", why: `red: ${names.join(", ") || AGGREGATE}` };
	if (reruns >= MAX_RERUNS)
		return {
			kind: "block",
			why: `still red after ${reruns} reruns: ${[...ci.infra, ...ci.cancelled].join(", ")}`,
		};
	return {
		kind: "rerun",
		why: ci.infra.length
			? `infrastructure: ${ci.infra.join(", ")}`
			: `cancelled: ${ci.cancelled.join(", ")}`,
	};
}

/** A queue entry, as land.json stores it. */
export type Entry = {
	pr: number;
	/** queued: waiting its turn; ready: green, waiting for a maintainer's merge; blocked: red, conflicting by hand or
	 * skipped, until its head changes. */
	status: "queued" | "ready" | "blocked" | "merged" | "dropped";
	/** The head the status was decided on: a blocked PR becomes queued again when its head moves. */
	head?: string;
	reason?: string;
	/** Reruns spent on `head`. */
	reruns: number;
	added: string;
};

/** Entries still in play, in queue order: queued, ready, and blocked ones whose head moved since they were blocked. */
export function landable(
	entries: Entry[],
	heads: Map<number, string>,
): Entry[] {
	return entries.filter(
		(e) =>
			e.status === "queued" ||
			e.status === "ready" ||
			(e.status === "blocked" && heads.has(e.pr) && heads.get(e.pr) !== e.head),
	);
}

// A conflict hunk in any of git's styles: `merge` (ours ======= theirs), `diff3` and `zdiff3` (ours ||||||| base
// ======= theirs; zdiff3 is common as a global setting).
const CONFLICT =
	/^<{7} [^\n]*\n([\s\S]*?)(?:^\|{7}[^\n]*\n([\s\S]*?))?^={7}\n([\s\S]*?)^>{7} [^\n]*\n/gm;
// docs/pt-BR pages write the sha quoted (`source_sha: "4ec6…"`); unquoted is accepted too.
const SOURCE_SHA = /^source_sha: *("?)[0-9a-f]*\1$/;

/**
 * The one conflict the queue resolves itself (docs/AGENTS.md: a pt-BR page records the English it translates):
 * when every conflict hunk of a docs/pt-BR page only disagrees on its `source_sha:` line, the answer is the hash of the
 * merged English page, written in the page's own quoting. Any other hunk returns null: a person (or the PR's owner)
 * resolves it.
 */
export function resolveSourceSha(
	text: string,
	englishSha: string,
): string | null {
	// A Windows checkout (core.autocrlf) gives CRLF lines; resolve on LF and give the page its own line ends back.
	const crlf = text.includes("\r\n");
	if (crlf) text = text.replaceAll("\r\n", "\n");
	let ok = true;
	const out = text.replace(
		CONFLICT,
		(_m, ours: string, base: string | undefined, theirs: string) => {
			const lines = [ours, base ?? "", theirs]
				.flatMap((s) => s.split("\n"))
				.filter((l) => l !== "");
			if (!lines.length || !lines.every((l) => SOURCE_SHA.test(l))) ok = false;
			const quote = lines.some((l) => l.includes('"')) ? '"' : "";
			return `source_sha: ${quote}${englishSha}${quote}\n`;
		},
	);
	if (!ok || out === text) return null;
	return crlf ? out.replaceAll("\n", "\r\n") : out;
}

/** The English page a pt-BR page translates: docs/pt-BR/x.md → docs/x.md. Null for any other path. */
export function englishOf(path: string): string | null {
	const m = /^docs\/pt-BR\/(.+\.md)$/.exec(path);
	return m ? `docs/${m[1]}` : null;
}
