// What a macOS job of CircleCI (.circleci/config.yml) has for a commit: waits for it and downloads the release's binaries,
// or (`--job`) says whether a test job passed. With nothing to use it says why, and GitHub's own Mac does the work: a
// release never fails because of CircleCI. No token on either side: the project is public, so its API answers anybody.
// What it accepts: the job of a push webhook of this repository, not of a fork and not one started by hand with another
// configuration, on exactly this commit. release.yml then compares the commit inside the archive before it signs.
// Usage: bun scripts/circleci-mac.ts <sha> --out <dir> | --job <name> [--grace 180] [--minutes 45] [--json]
//   --grace: seconds until a commit with no job there is given up
//   exit 0 the archive is in <dir>, or the job passed; 1 the job failed (`--job` only); 3 nothing to use, the reason is on
//   stdout; 2 usage
import { mkdirSync } from "node:fs";
import { join } from "node:path";

export const REPO = "codeatlasdev/atlas";
export const JOB = "macos-binaries";
export const ARCHIVE = "atlas-macos-unsigned.tgz";
/** A push reaches CircleCI within seconds: after this there will be no pipeline. */
export const NO_PIPELINE_MS = 3 * 60_000;
/** Longer than this without a machine and GitHub's own Mac is the faster way. */
export const NOT_STARTED_MS = 10 * 60_000;

export interface Pipeline {
  id: string;
  created_at: string;
  errors: { message: string }[];
  trigger: { type: string };
  vcs?: { revision?: string; origin_repository_url?: string; target_repository_url?: string };
}
export interface Workflow {
  id: string;
  status: string;
}
export interface Job {
  name: string;
  status: string;
  job_number?: number;
  started_at?: string | null;
  stopped_at?: string | null;
}
export type Verdict = { state: "wait"; why: string } | { state: "ready"; job: number } | { state: "failed"; job: number } | { state: "none"; why: string };

/** The pipelines a push of this commit to this repository started. */
export function ours(pipelines: Pipeline[], sha: string): Pipeline[] {
  const here = `https://github.com/${REPO}`;
  return pipelines.filter((p) => p.trigger.type === "webhook" && p.vcs?.revision === sha && p.vcs.origin_repository_url === here && p.vcs.target_repository_url === here);
}

/** What the job `name` of those pipelines says. `waited` counts from the start of this script. */
export function verdict(pipelines: Pipeline[], jobs: Job[], waited: number, name = JOB, grace = NO_PIPELINE_MS, now = Date.now()): Verdict {
  const mine = jobs.filter((j) => j.name === name);
  const done = mine.find((j) => j.status === "success" && j.job_number);
  if (done) return { state: "ready", job: done.job_number! };
  if (!mine.length) {
    const error = pipelines.flatMap((p) => p.errors)[0]?.message;
    if (error) return { state: "none", why: `its configuration was refused: ${error}` };
    if (waited >= grace) return { state: "none", why: pipelines.length ? "the push started no macOS job (branch filter)" : "it saw no push of this commit" };
    return { state: "wait", why: "no job yet" };
  }
  const running = mine.find((j) => j.status === "running");
  if (running) return { state: "wait", why: `job ${running.job_number} is running` };
  const queued = mine.find((j) => ["queued", "not_running", "blocked", "not_run", "retried"].includes(j.status));
  // The free plan has one Mac at a time: behind another job of this commit, the turn comes.
  const busy = jobs.find((j) => j.status === "running");
  if (queued && busy) return { state: "wait", why: `${queued.status}, after ${busy.name}` };
  const free = Math.max(0, ...jobs.map((j) => Date.parse(j.stopped_at ?? "") || 0));
  if (queued) return Math.min(waited, now - free) > NOT_STARTED_MS ? { state: "none", why: `no machine after ${NOT_STARTED_MS / 60_000} minutes (${queued.status})` } : { state: "wait", why: queued.status };
  // Only a job that ran to its own end says something about the commit; a lost machine or a refused run does not.
  const failed = mine.find((j) => j.status === "failed" && j.job_number);
  if (failed) return { state: "failed", job: failed.job_number! };
  return { state: "none", why: `its job ended ${mine.map((j) => j.status).join(", ")}` };
}

const API = process.env.CIRCLECI_API ?? "https://circleci.com/api/v2";
const SLUG = `gh/${REPO}`;

async function get<T>(path: string): Promise<T> {
  const r = await fetch(`${API}/${path}`, { signal: AbortSignal.timeout(20_000) });
  if (!r.ok) throw new Error(`${path.split("?")[0]}: ${r.status}`);
  return (await r.json()) as T;
}

async function pipelinesOf(sha: string): Promise<Pipeline[]> {
  const all: Pipeline[] = [];
  let next: string | null = "";
  // Every push of every branch is a pipeline here, newest first.
  for (let page = 0; page < 5 && next !== null; page++) {
    const r: { items: Pipeline[]; next_page_token: string | null } = await get(`project/${SLUG}/pipeline${next ? `?page-token=${encodeURIComponent(next)}` : ""}`);
    all.push(...ours(r.items, sha));
    if (all.length) break;
    next = r.next_page_token;
  }
  return all;
}

async function look(sha: string, waited: number, job: string, grace: number): Promise<Verdict> {
  const pipelines = await pipelinesOf(sha);
  const jobs: Job[] = [];
  for (const p of pipelines)
    for (const w of (await get<{ items: Workflow[] }>(`pipeline/${p.id}/workflow`)).items) jobs.push(...(await get<{ items: Job[] }>(`workflow/${w.id}/job`)).items);
  return verdict(pipelines, jobs, waited, job, grace);
}

async function download(job: number, dir: string): Promise<string> {
  const { items } = await get<{ items: { path: string; url: string }[] }>(`project/${SLUG}/${job}/artifacts`);
  const url = items.find((a) => a.path.endsWith(`/${ARCHIVE}`) || a.path === ARCHIVE)?.url;
  if (!url) throw new Error(`job ${job} kept no ${ARCHIVE}`);
  const r = await fetch(url, { signal: AbortSignal.timeout(300_000) });
  if (!r.ok) throw new Error(`${ARCHIVE}: ${r.status}`);
  mkdirSync(dir, { recursive: true });
  await Bun.write(join(dir, ARCHIVE), r);
  return join(dir, ARCHIVE);
}

async function main(args: string[]): Promise<number> {
  const flag = (name: string) => {
    const at = args.indexOf(name);
    return at < 0 ? undefined : args.splice(at, 2)[1];
  };
  const out = flag("--out");
  const job = flag("--job");
  const grace = Number(flag("--grace") ?? NO_PIPELINE_MS / 1000) * 1000;
  const minutes = Number(flag("--minutes") ?? 45);
  const json = args.includes("--json");
  const sha = args[0] ?? "";
  if (!out === !job || !(grace >= 0) || !/^[0-9a-f]{40}$/.test(sha) || !(minutes >= 0)) {
    console.error("usage: bun scripts/circleci-mac.ts <full sha> --out <dir> | --job <name> [--grace 180] [--minutes 45] [--json]");
    return 2;
  }
  const say = (r: { ready: boolean; job?: number; file?: string; why?: string }) => {
    console.log(json ? JSON.stringify(r) : r.ready ? r.file ? `CircleCI compiled ${sha} in job ${r.job}: ${r.file}` : `passed: ${page(r.job!)}` : `nothing from CircleCI: ${r.why}`);
    return r.ready ? 0 : 3;
  };
  const page = (n: number) => `https://circleci.com/gh/${REPO}/${n}`;
  const start = Date.now();
  const poll = Number(process.env.CIRCLECI_POLL_SECS ?? 15) * 1000;
  for (let last = ""; ; await Bun.sleep(poll)) {
    const waited = Date.now() - start;
    try {
      const v = await look(sha, waited, job ?? JOB, grace);
      if (v.state === "ready") return say({ ready: true, job: v.job, file: out && (await download(v.job, out)) });
      if (v.state === "failed") {
        if (out) return say({ ready: false, why: `its job ${v.job} failed` });
        console.log(json ? JSON.stringify({ ready: false, failed: true, job: v.job }) : `failed: ${page(v.job)}`);
        return 1;
      }
      if (v.state === "none") return say({ ready: false, why: v.why });
      if (v.why !== last) console.error((last = v.why));
    } catch (e) {
      // A moment without an answer is no verdict: the deadline is.
      console.error((last = e instanceof Error ? e.message : String(e)));
      if (last.endsWith("/pipeline: 404")) return say({ ready: false, why: "the project is not set up there" });
    }
    if (waited + poll > minutes * 60_000) return say({ ready: false, why: `not ready after ${minutes} minutes (${last})` });
  }
}

if (import.meta.main) process.exit(await main(process.argv.slice(2)));
