// A CI job that failed by GitHub's infrastructure, not by the commit: the pure rules and the GitHub reads shared by
// scripts/ci-rerun-lost.ts (reruns it, issue #520) and `bun run pr:merge` (tells a maintainer "rerun pending" instead
// of a bare "failure"). Each kind is one annotation GitHub puts on the job, and the only mark of it (no log exists):
//   lost         "The hosted runner lost communication with the server. Anything in your workflow that ..."
//                (a hosted Windows runner died mid-step; GitHub notices ~45 min later and ends the job as a failure)
//   unavailable  "The job was not acquired by Runner of type hosted even after multiple attempts"
//                (no hosted runner took the job, e.g. macOS arm64 capacity; the job ends cancelled, not failure)
//   stalled      "The job has exceeded the maximum execution time of 30m0s" + "The operation was canceled.", on the
//                Windows Rust job only: it has a timeout on every step, so only its own limit can end it when the VM
//                froze and the runner stopped running steps (GitHub would only notice ~45 min later, as `lost`)
//   mirror       "ci-apt: the apt mirror is too slow or down ..." (scripts/ci-apt.sh gave up after two timed-out tries, #604)
import { ghOut } from "./gh";

export type Infra = "lost" | "unavailable" | "stalled" | "mirror";
/** One kind: the annotation that marks it, the jobs it counts for (all when absent) and the annotations GitHub adds next to it. */
type Rule = { kind: Infra; re: RegExp; job?: RegExp; also?: RegExp };
const RULES: Rule[] = [
  { kind: "lost", re: /hosted runner lost communication with the server/i },
  { kind: "unavailable", re: /job was not acquired by runner of type hosted even after multiple attempts/i },
  // ci.yml `rust-windows` has a timeout on each step, so only its own limit can end it when the VM froze: it cannot be a hang.
  { kind: "stalled", re: /the job has exceeded the maximum execution time/i, job: /^Rust \(Windows\b/, also: /^the operation was canceled\.?$/i },
  // scripts/ci-apt.sh, when both tries of a download ran out of time; GitHub adds the exit code of the step.
  { kind: "mirror", re: /ci-apt: the apt mirror is too slow or down/i, also: /^process completed with exit code \d+\.?$/i },
];
const WORDS: Record<Infra, string> = {
  lost: "runner lost",
  unavailable: "no runner was available",
  stalled: "runner stalled until the job's time limit",
  mirror: "apt mirror too slow",
};

/** A run is rerun while its attempt number is below this: attempts 1 and 2 are rerun, attempt 3 stays red. */
export const MAX_ATTEMPTS = 3;
/** The aggregate job (ci.yml `ci`): red whenever any job it needs is red, so it says nothing of its own. */
export const AGGREGATE = "CI";

const FAILED: Record<string, true> = { failure: true, timed_out: true, startup_failure: true };
/** A job conclusion that is a failure (skipped, success and a job still running are not; cancelled is its own case). */
export const failed = (conclusion: string | null): boolean => conclusion !== null && FAILED[conclusion] === true;

export type Job = {
  /** The job's id (set by fetchJobs; the rules do not need it). */
  id?: number;
  name: string;
  conclusion: string | null;
  /** The messages of the job's failure-level annotations (only read for a failed or cancelled job). */
  failures: string[];
};

/** The infrastructure kinds that ended a job: every failure annotation is one of them (and at least one exists), else none. */
export function infraKinds(j: Job): Infra[] {
  const rules = RULES.filter((r) => !r.job || r.job.test(j.name));
  const marked = rules.filter((r) => j.failures.some((m) => r.re.test(m)));
  const kinds: Infra[] = [];
  for (const m of j.failures) {
    if (marked.some((r) => r.also?.test(m))) continue;
    const hit = rules.find((r) => r.re.test(m));
    if (!hit) return [];
    if (!kinds.includes(hit.kind)) kinds.push(hit.kind);
  }
  return kinds;
}

/** "runner lost", "no runner was available" or both, for the kinds seen. */
export const infraWords = (kinds: Infra[]): string => kinds.map((k) => WORDS[k]).join(" and ");

/**
 * The jobs that matter, by why they ended: `infra` (names) with the `kinds` seen, `real` failures, `cancelled` (by
 * hand or by a newer push: no infrastructure annotation). The aggregate job is skipped.
 */
export function classify(jobs: Job[]): { infra: string[]; kinds: Infra[]; real: string[]; cancelled: string[] } {
  const out = { infra: [] as string[], kinds: [] as Infra[], real: [] as string[], cancelled: [] as string[] };
  for (const j of jobs) {
    if (j.name === AGGREGATE || !(j.conclusion === "cancelled" || failed(j.conclusion))) continue;
    const kinds = infraKinds(j);
    if (kinds.length) {
      out.infra.push(j.name);
      for (const k of kinds) if (!out.kinds.includes(k)) out.kinds.push(k);
    } else (j.conclusion === "cancelled" ? out.cancelled : out.real).push(j.name);
  }
  return out;
}

/** The kinds when the run is red and every job that failed in it ended by infrastructure, nothing else; else null. */
export function infraOnly(jobs: Job[]): Infra[] | null {
  const c = classify(jobs);
  return c.infra.length > 0 && c.real.length === 0 && c.cancelled.length === 0 ? c.kinds : null;
}

export type RerunFacts = {
  conclusion: string | null; // the run's
  attempt: number;
  /** The run's head is still the tip of its branch: a run a newer push superseded is not worth a rerun. */
  headIsTip: boolean;
  jobs: Job[];
};

/** `job`: rerun that one job (and what needs it) instead of every failed job of the run. */
export function decideRerun(f: RerunFacts): { rerun: boolean; why: string; job?: number } {
  if (f.conclusion !== "failure") return { rerun: false, why: `the run concluded ${f.conclusion}, not failure` };
  if (f.attempt >= MAX_ATTEMPTS) return { rerun: false, why: `attempt ${f.attempt} of ${MAX_ATTEMPTS}: no more reruns` };
  if (!f.headIsTip) return { rerun: false, why: "the head is no longer the tip of its branch: a newer run supersedes this one" };
  const c = classify(f.jobs);
  if (c.real.length) {
    // A job no runner ever took has no verdict to overwrite: it alone runs again, the failures stay red. One per
    // attempt (a second POST is refused while the run runs); the next completed attempt picks up the next one.
    const never = c.cancelled.length ? undefined : f.jobs.find((j) => infraKinds(j).join() === "unavailable" && j.id !== undefined);
    if (never) return { rerun: true, job: never.id, why: `${infraWords(["unavailable"])}: ${never.name}; the real failures stay red: ${c.real.join(", ")}` };
    return { rerun: false, why: `a real failure, not infrastructure: ${c.real.join(", ")}` };
  }
  if (c.cancelled.length) return { rerun: false, why: `cancelled: ${c.cancelled.join(", ")}` };
  if (!c.infra.length) return { rerun: false, why: "no job ended by infrastructure (a lost or unavailable runner)" };
  return { rerun: true, why: `${infraWords(c.kinds)}: ${c.infra.join(", ")}` };
}

/** One job of an attempt as the jobs API lists it: `steps` is how many steps it ran (a job no runner took ran none). */
export type JobRow = { id: number; name: string; conclusion: string | null; steps: number };

/** The jobs of one attempt of a run, without their annotations (one request). */
export async function listJobs(repo: string, runId: number, attempt: number): Promise<JobRow[]> {
  const raw = await ghOut(
    "api",
    `repos/${repo}/actions/runs/${runId}/attempts/${attempt}/jobs`,
    "--paginate",
    "--jq",
    ".jobs[] | {id, name, conclusion, steps: (.steps | length)}",
  );
  return raw
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l));
}

/** The messages of a job's failure-level annotations. */
export async function failureMessages(repo: string, jobId: number): Promise<string[]> {
  return JSON.parse(
    await ghOut("api", `repos/${repo}/check-runs/${jobId}/annotations?per_page=100`, "--jq", '[.[] | select(.annotation_level == "failure") | .message]'),
  );
}

/** The jobs of one attempt of a run, with the failure annotations of those that failed or were cancelled. */
export async function fetchJobs(repo: string, runId: number, attempt: number): Promise<Job[]> {
  const jobs = await listJobs(repo, runId, attempt);
  return Promise.all(
    jobs.map(async (j) => {
      const readable = j.name !== AGGREGATE && (j.conclusion === "cancelled" || failed(j.conclusion));
      const failures = readable ? await failureMessages(repo, j.id) : [];
      return { id: j.id, name: j.name, conclusion: j.conclusion, failures };
    }),
  );
}

/** A macOS job that no runner took: cancelled with no step run (the queue gave up after ~15 min, #547, #1424). */
export const macNoRunner = (j: { name: string; conclusion: string | null; steps: number }): boolean =>
  /macos/i.test(j.name) && j.conclusion === "cancelled" && j.steps === 0;

/**
 * The macOS no-runner cancels of the CI runs created since `since` (an ISO date): every attempt of every run that failed or
 * was rerun. A run a newer push cancelled is skipped (its queued macOS job ends cancelled with no step too). Attempts are
 * read in parallel, a handful at a time.
 */
export async function macNoRunnerSince(repo: string, since: string): Promise<{ cancels: number; runs: number; withCancels: number }> {
  const raw = await ghOut(
    "api",
    `repos/${repo}/actions/workflows/ci.yml/runs?created=%3E%3D${since}&per_page=100`,
    "--paginate",
    "--jq",
    ".workflow_runs[] | {id, attempt: .run_attempt, conclusion}",
  );
  const runs = raw
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l) as { id: number; attempt: number; conclusion: string | null })
    .filter((r) => r.conclusion !== "cancelled" && (r.conclusion === "failure" || r.attempt > 1));
  const counts: number[] = new Array(runs.length).fill(0);
  let next = 0;
  const worker = async () => {
    for (let i = next++; i < runs.length; i = next++) {
      for (let a = 1; a <= runs[i].attempt; a++) counts[i] += (await listJobs(repo, runs[i].id, a)).filter(macNoRunner).length;
    }
  };
  await Promise.all(Array.from({ length: Math.min(8, runs.length) }, worker));
  return { cancels: counts.reduce((a, b) => a + b, 0), runs: runs.length, withCancels: counts.filter((n) => n > 0).length };
}
