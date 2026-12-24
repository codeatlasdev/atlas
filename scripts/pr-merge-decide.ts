// The decision behind `bun run pr:merge`: pure, so every refusal is a table row in pr-merge.test.ts. Each reason
// carries the fix, because the reader is usually an agent that has to act on it without asking.
import { type Infra, MAX_ATTEMPTS, infraWords } from "./ci-lost-runner";
import { type Signoff, squashBody } from "./pr-closes";

export type Run = {
  headSha: string;
  status: string;
  conclusion: string | null;
  createdAt: string;
  url: string;
  /** The run id and attempt, and the infrastructure kinds when every job that failed in it ended that way (ci-lost-runner.ts). */
  id?: number;
  attempt?: number;
  infra?: Infra[] | null;
  /** The run's title (`run-name` of ci.yml). */
  title?: string;
};

/** In the title of a ci.yml run that was dispatched without the macOS jobs: it tests a topic branch, it gates nothing. */
export const MACOS_LEFT_OUT = "[macOS left out]";

/** One check of the head: a check run (with the workflow file that made it) or a commit status. */
export type Check = {
  /** The check run id; a later run of the same check has a higher one. A commit status has none. */
  id?: number;
  name: string;
  /** The workflow file (`pr.yml`) of a GitHub Actions check run. */
  workflow?: string;
  /** The workflow run that made it, for the rerun command. */
  runId?: number;
  status: string; // queued | in_progress | completed (a commit status: pending is in_progress)
  conclusion: string | null;
  url: string;
};

export type Facts = {
  repo: string; // owner/repo
  number: number;
  title: string;
  state: string; // OPEN | CLOSED | MERGED
  isDraft: boolean;
  headBranch: string;
  headSha: string; // the pull request's headRefOid
  baseRef: string;
  behindBy: number; // commits of the base the head does not have
  branchTip: string | null; // the tip of the head branch on its repository right now (null: no such branch)
  runs: Run[]; // ci.yml runs found for this head sha
  checks: Check[]; // every check run and commit status of this head sha, superseded ones included
  required: string[]; // the contexts the base branch's ruleset requires
  linked: string[]; // closingIssuesReferences as owner/repo#N
  signoff: Signoff | null; // git config user.name / user.email
  login: string; // gh api user
  maintainer: boolean; // active member of atlas-maintainers
  subject?: string; // --subject
  queue?: Queue | null; // set when the base branch's rules include a merge queue
};

export type Queue = {
  /** The repository's squash commit title and message settings, "PR_TITLE PR_BODY" when the queue can write ours. */
  squash: string;
  mergeable: string; // MERGEABLE | CONFLICTING | UNKNOWN
  entry: { position: number } | null; // already queued
};

/** The only settings under which the queue's commit is the pull request's title and body (GraphQL takes no message). */
export const QUEUE_SQUASH = "PR_TITLE PR_BODY";

export type Decision = { decision: "merge" | "enqueue" | "queued" | "refuse"; reasons: string[]; subject: string; body: string };

// The same grammar as scripts/check-pr-title.sh (the test runs both over one table so they cannot drift).
const TYPES = "feat|fix|perf|refactor|docs|test|build|ci|chore|revert|style";
const CONVENTIONAL = new RegExp(`^(${TYPES})(\\([a-z0-9][a-z0-9._/-]*\\))?!?: [^\\s].*$`);
export const conventional = (title: string): boolean => CONVENTIONAL.test(title) || /^Revert ".+"$/.test(title);

// The same grammar as `placeholder` in scripts/check-dco.sh: an e-mail nobody can be reached at, or a template name.
const PLACEHOLDER_EMAIL =
  /@(([^@]+\.)?example\.(com|org|net)|.+\.(example|test|invalid|localhost|local|localdomain)|localhost)$/;
const PLACEHOLDER_NAME = /^(your[ _-]?name|first[ _-]?user|test[ _-]?user|example[ _-]?user|user[ _-]?name)$/;
export const placeholder = (s: Signoff): boolean =>
  PLACEHOLDER_EMAIL.test(s.email.toLowerCase()) || PLACEHOLDER_NAME.test(s.name.toLowerCase());

/** The newest full ci.yml run of exactly this commit. A run of another sha, one that left macOS out, or the status
 * rollup, says nothing about it. */
export function runFor(runs: Run[], sha: string): Run | null {
  const mine = runs.filter((r) => r.headSha === sha && !r.title?.includes(MACOS_LEFT_OUT)).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  return mine[0] ?? null;
}

const PASSING = new Set(["success", "skipped", "neutral"]);

/**
 * One reason per check of the head that is not done or not green. Only the newest run of a check counts (same
 * workflow file and name): pr.yml cancels its running check when the title is edited, and a failed job that was
 * rerun is judged by the rerun. A required context that no check reported is a refusal too: "no run" is not "green".
 * ci.yml's jobs are judged by the ci.yml run itself (infrastructure reruns, issue #520), so they are not listed twice.
 *
 * `mergeable` is not a check (issue #1024): a CONFLICTING pull request is always behind its base, and `decide()`
 * refuses `behindBy > 0` with `git merge origin/<base>`; only with a merge queue does it read `mergeable` itself.
 */
export function checkReasons(checks: Check[], required: string[], short: string): string[] {
  const newest = new Map<string, Check>();
  for (const c of checks) {
    const key = `${c.workflow ?? ""}\0${c.name}`;
    const seen = newest.get(key);
    if (!seen || (c.id ?? 0) > (seen.id ?? 0)) newest.set(key, c);
  }
  const reasons: string[] = [];
  for (const c of newest.values()) {
    if (c.workflow === "ci.yml") continue;
    const label = c.workflow ? `${c.name} (${c.workflow})` : c.name;
    if (c.status !== "completed") {
      reasons.push(`check ${label} is ${c.status}: wait for it to finish, then rerun (${c.url})`);
    } else if (PASSING.has(c.conclusion ?? "")) {
      continue;
    } else if (c.conclusion === "cancelled") {
      const rerun = c.runId === undefined ? "rerun it" : `\`gh run rerun ${c.runId} --failed\``;
      reasons.push(`check ${label} was cancelled and nothing replaced it: ${rerun}, then rerun this (${c.url})`);
    } else if (c.conclusion === "action_required") {
      reasons.push(`check ${label} concluded action_required: a maintainer approves the run, then rerun this (${c.url})`);
    } else {
      const logs = c.runId === undefined ? "" : `\`gh run view --log-failed ${c.runId}\`; `;
      reasons.push(`check ${label} concluded ${c.conclusion}: fix it and push (${logs}${c.url})`);
    }
  }
  const reported = new Set(checks.map((c) => c.name));
  for (const name of required) {
    if (!reported.has(name)) {
      reasons.push(
        `required check ${name} has not run on ${short}: wait for it to start, then rerun; if nothing starts, push a commit so the workflow triggers again`,
      );
    }
  }
  return reasons;
}

export function decide(f: Facts): Decision {
  const reasons: string[] = [];
  const short = f.headSha.slice(0, 8);

  if (f.state !== "OPEN") reasons.push(`#${f.number} is ${f.state}, not OPEN: nothing to merge`);
  if (f.isDraft) reasons.push(`#${f.number} is a draft: finish it, then \`gh pr ready ${f.number}\``);

  // With a queue, being behind is its business: it tests the pull request on top of the base. A conflict is not.
  if (f.queue) {
    if (f.queue.mergeable === "CONFLICTING") {
      reasons.push(`branch conflicts with ${f.baseRef}: \`git merge origin/${f.baseRef}\`, resolve, push, and wait for CI on the new head`);
    }
    if (f.queue.squash !== QUEUE_SQUASH) {
      reasons.push(
        `the repository's squash settings are ${f.queue.squash}, so the queue would write another message: apply the settings of .github/merge-queue.json (${QUEUE_SQUASH})`,
      );
    }
  } else if (f.behindBy > 0) {
    reasons.push(
      `branch is ${f.behindBy} commit(s) behind ${f.baseRef}: merge ${f.baseRef} into it (\`git merge origin/${f.baseRef}\`), push, and wait for CI on the new head`,
    );
  }

  if (f.branchTip === null) {
    reasons.push(`branch ${f.headBranch} no longer exists on its repository, so the head ${short} cannot be confirmed`);
  } else if (f.branchTip !== f.headSha) {
    reasons.push(
      `PR head ${short} is not the tip of ${f.headBranch} (${f.branchTip.slice(0, 8)}): a push has not reached the pull request yet; wait and rerun`,
    );
  }

  const run = runFor(f.runs, f.headSha);
  if (!run && f.runs.some((r) => r.headSha === f.headSha)) {
    reasons.push(`every CI run of head ${short} left macOS out: \`gh workflow run CI --ref ${f.headBranch}\`, wait for it, then rerun`);
  } else if (!run) {
    reasons.push(
      `no CI run for head ${short} (a run of an older commit does not count): push it, or \`gh workflow run CI --ref ${f.headBranch}\`, then rerun`,
    );
  } else if (run.status !== "completed") {
    reasons.push(`CI for head ${short} is ${run.status}: wait for it to complete, then rerun (${run.url})`);
  } else if (run.conclusion !== "success") {
    const attempt = run.attempt ?? 1;
    const why = run.infra?.length ? infraWords(run.infra) : null;
    if (why && attempt < MAX_ATTEMPTS) {
      reasons.push(
        `CI for head ${short} concluded ${run.conclusion} only by infrastructure (${why}): ${why}, rerun pending (attempt ${attempt} of ${MAX_ATTEMPTS}, ci-rerun-lost.yml): wait for the new attempt, then rerun (${run.url})`,
      );
    } else if (why) {
      reasons.push(
        `CI for head ${short} concluded ${run.conclusion} only by infrastructure (${why}), on every attempt (${attempt} of ${MAX_ATTEMPTS}): no rerun is pending; \`gh run rerun --failed ${run.id ?? run.url}\` once, then rerun this (${run.url})`,
      );
    } else {
      reasons.push(`CI for head ${short} concluded ${run.conclusion}: fix it and push (\`gh run view --log-failed ${run.url}\`)`);
    }
  }

  reasons.push(...checkReasons(f.checks, f.required, short));

  if (!conventional(f.title)) {
    reasons.push(
      `title is not a conventional commit subject: "${f.title}" (use "<type>(<scope>): <summary>", \`gh pr edit ${f.number} --title …\`)`,
    );
  }

  let signoff = f.signoff;
  if (!signoff || !signoff.name.trim() || !signoff.email.trim()) {
    signoff = null;
    reasons.push("git config user.name / user.email are not set: the squash needs your Signed-off-by (`git config --global user.name …`)");
  } else if (placeholder(signoff)) {
    reasons.push(
      `git identity is a placeholder (${signoff.name} <${signoff.email}>): set your real user.name / user.email, nobody can be credited otherwise`,
    );
    signoff = null;
  }

  if (!f.maintainer) {
    reasons.push(
      `${f.login || "this gh login"} is not an active member of atlas-maintainers: only a maintainer merges (run \`gh auth status\` to see which account is in use)`,
    );
  }

  const title = f.subject?.trim() || f.title.trim();
  const suffix = ` (#${f.number})`;
  const subject = title.endsWith(suffix.trim()) ? title : `${title}${suffix}`;
  if (f.subject !== undefined && !conventional(subject)) {
    reasons.push(`--subject is not a conventional commit subject: "${subject}"`);
  }

  const ready = f.queue ? (f.queue.entry ? "queued" : "enqueue") : "merge";
  return {
    // A queued entry is GitHub's to judge now: report it whatever changed since.
    decision: ready === "queued" ? ready : reasons.length ? "refuse" : ready,
    reasons: ready === "queued" ? [] : reasons,
    subject,
    body: squashBody(f.linked, f.repo, signoff),
  };
}
