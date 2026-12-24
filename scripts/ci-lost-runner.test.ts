// The rules of a rerun for a job that ended by GitHub's infrastructure (a lost runner, no runner available;
// decideRerun, a table), and scripts/ci-rerun-lost.ts end to end against a fake `gh` (reads, and the one POST it may make).
import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type Job, type RerunFacts, classify, decideRerun, infraOnly, infraWords } from "./ci-lost-runner";
import { LABEL } from "./ci-stall-report";

const LOST_MSG =
  "The hosted runner lost communication with the server. Anything in your workflow that terminates the runner process, starves it for CPU/Memory, or blocks its network access can cause this error.";
const win = (o: Partial<Job> = {}): Job => ({ name: "Rust (Windows, full workspace)", conclusion: "failure", failures: [LOST_MSG], ...o });
const aggregate: Job = { name: "CI", conclusion: "failure", failures: [] };
const green: Job = { name: "Rust (Linux)", conclusion: "success", failures: [] };
const realFailure: Job = { name: "Rust (macOS)", conclusion: "failure", failures: ["Process completed with exit code 100."] };
// Seen on #547 (run 44121673101): macOS arm64 capacity. The job ends `cancelled`, with this one failure annotation.
const NOT_ACQUIRED_MSG = "The job was not acquired by Runner of type hosted even after multiple attempts";
const mac = (o: Partial<Job> = {}): Job => ({ name: "Rust (macOS)", conclusion: "cancelled", failures: [NOT_ACQUIRED_MSG], ...o });
// What a job that reached its `timeout-minutes` shows (seen on run 44413383839, "Repo scripts (ubuntu-latest)", 15 min): it ends
// `cancelled` with these two failure annotations. The Windows job (ci.yml `rust-windows`) puts a timeout on each step, so
// when only the job's own limit fires the runner stopped running the steps (#520: a frozen VM, no step timeout ever fires).
const TIMEOUT_MSGS = ["The job has exceeded the maximum execution time of 30m0s", "The operation was canceled."];
const stalled = (o: Partial<Job> = {}): Job => ({ name: "Rust (Windows, full workspace)", conclusion: "cancelled", failures: TIMEOUT_MSGS, ...o });
// What ci-apt.sh leaves when its mirror stalled twice (run 44425249926, "Rust (Linux)"): its own annotation, and GitHub's for the exit code.
const MIRROR_MSGS = ["ci-apt: the apt mirror is too slow or down (the download did not finish in two tries of 150s); rerun the job", "Process completed with exit code 1."];
const mirror = (o: Partial<Job> = {}): Job => ({ name: "Rust (Linux)", conclusion: "failure", failures: MIRROR_MSGS, ...o });
const base: RerunFacts = { conclusion: "failure", attempt: 1, headIsTip: true, jobs: [green, win(), aggregate] };

describe("decideRerun", () => {
  test.each<[string, Partial<RerunFacts>, boolean, RegExp]>([
    ["only a lost runner (the aggregate job is red too) -> rerun", {}, true, /runner lost: Rust \(Windows/],
    ["lost runner on attempt 2 -> rerun again", { attempt: 2 }, true, /runner lost/],
    ["two lost runners -> rerun", { jobs: [win(), win({ name: "Installer (Windows)" }), aggregate] }, true, /Rust \(Windows.*Installer/],
    ["a job that timed out with the lost annotation -> rerun", { jobs: [win({ conclusion: "timed_out" }), aggregate] }, true, /runner lost/],
    ["only 'not acquired' (the job ended cancelled) -> rerun", { jobs: [mac(), green, aggregate] }, true, /no runner was available: Rust \(macOS\)/],
    ["'not acquired' on a job that ended failure -> rerun", { jobs: [mac({ conclusion: "failure" }), aggregate] }, true, /no runner was available/],
    ["lost + not acquired -> rerun, both named", { jobs: [win(), mac(), aggregate] }, true, /runner lost and no runner was available: Rust \(Windows.*Rust \(macOS\)/],
    ["not acquired + a real failure -> rerun only the job that never started", { jobs: [mac({ id: 15 }), win({ name: "Rust (Linux)", failures: ["Process completed with exit code 1."] }), aggregate] }, true, /no runner was available: Rust \(macOS\); .*stay red: Rust \(Linux\)/],
    ["not acquired + a job cancelled by hand -> none", { jobs: [mac({ id: 15 }), { name: "Site build", conclusion: "cancelled", failures: [] }, realFailure, aggregate] }, false, /real failure/],
    ["lost + a real failure -> none", { jobs: [win(), realFailure, aggregate] }, false, /real failure.*Rust \(macOS\)/],
    ["a real failure only -> none", { jobs: [realFailure, aggregate] }, false, /real failure/],
    ["attempt 3 -> none", { attempt: 3 }, false, /attempt 3 of 3/],
    ["attempt 3 with 'not acquired' -> none", { attempt: 3, jobs: [mac(), aggregate] }, false, /attempt 3 of 3/],
    ["the run was cancelled -> none", { conclusion: "cancelled" }, false, /concluded cancelled/],
    ["the run succeeded -> none", { conclusion: "success", jobs: [green] }, false, /concluded success/],
    ["a job cancelled by hand (no annotation) next to the lost one -> none", { jobs: [win(), { name: "Site build", conclusion: "cancelled", failures: [] }, aggregate] }, false, /cancelled: Site build/],
    ["a job cancelled with an unrelated annotation -> none", { jobs: [mac({ failures: ["The operation was canceled."] }), aggregate] }, false, /cancelled: Rust \(macOS\)/],
    ["the Windows job ended at its own time limit (its step timeouts never fired) -> rerun", { jobs: [stalled(), aggregate] }, true, /runner stalled until the job's time limit: Rust \(Windows/],
    ["another job that ran into its time limit is a hang or a slow mirror, not the platform -> none", { jobs: [stalled({ name: "Repo scripts (ubuntu-latest)" }), aggregate] }, false, /cancelled: Repo scripts/],
    ["the Windows job timed out next to a real failure -> none", { jobs: [stalled(), realFailure, aggregate] }, false, /real failure/],
    ["a time limit message next to a failure of the job's own -> none", { jobs: [stalled({ failures: [...TIMEOUT_MSGS, "Process completed with exit code 1."] }), aggregate] }, false, /cancelled|real failure/],
    ["a job whose apt mirror stalled twice (any job, its exit code annotation aside) -> rerun", { jobs: [mirror(), aggregate] }, true, /apt mirror too slow: Rust \(Linux\)/],
    ["the same job with a failure of its own as well -> none", { jobs: [mirror({ failures: [...MIRROR_MSGS, "error: could not compile `atlas-core`"] }), aggregate] }, false, /real failure/],
    ["an exit code annotation alone is a real failure -> none", { jobs: [mirror({ failures: [MIRROR_MSGS[1]] }), aggregate] }, false, /real failure/],
    ["a stalled mirror next to a real failure elsewhere -> none", { jobs: [mirror(), realFailure, aggregate] }, false, /real failure.*Rust \(macOS\)/],
    ["a newer push superseded the run -> none", { headIsTip: false }, false, /no longer the tip/],
    ["red with no infrastructure annotation (a bare failure) -> none", { jobs: [{ name: "Site build", conclusion: "failure", failures: [] }, aggregate] }, false, /real failure/],
    ["only the aggregate job is red -> none", { jobs: [green, aggregate] }, false, /no job ended by infrastructure/],
    ["an infrastructure annotation next to a real failure message in the same job -> none", { jobs: [win({ failures: [LOST_MSG, "Process completed with exit code 1."] }), aggregate] }, false, /real failure/],
  ])("%s", (_n, patch, rerun, why) => {
    const v = decideRerun({ ...base, ...patch });
    expect(v.rerun).toBe(rerun);
    expect(v.why).toMatch(why);
  });
});

test("classify skips the aggregate job and jobs that did not end badly, and lists the kinds seen", () => {
  expect(classify([green, win(), mac({ name: "Rust (macOS)" }), realFailure, aggregate, { name: "Mobile", conclusion: null, failures: [] }])).toEqual({
    infra: ["Rust (Windows, full workspace)", "Rust (macOS)"],
    kinds: ["lost", "unavailable"],
    real: ["Rust (macOS)"],
    cancelled: [],
  });
});

test("infraOnly is the same rule without attempt or head: attempt 3 is still 'only infrastructure'", () => {
  expect(infraOnly([green, win(), aggregate])).toEqual(["lost"]);
  expect(infraOnly([mac(), aggregate])).toEqual(["unavailable"]);
  expect(infraOnly([win(), mac(), aggregate])).toEqual(["lost", "unavailable"]);
  expect(infraOnly([win(), realFailure])).toBeNull();
  expect(infraOnly([green, aggregate])).toBeNull();
  expect(infraWords(["lost"])).toBe("runner lost");
  expect(infraWords(["unavailable"])).toBe("no runner was available");
});

// The CLI against a fake gh: jobs 11 (the lost Windows job), 12 (green), 13 (the aggregate), 14 (a real failure).
const FAKE_GH = `
import { appendFileSync, readFileSync } from "node:fs";
import { join } from "node:path";
const w = JSON.parse(readFileSync(join(import.meta.dir, "world.json"), "utf8"));
const a = process.argv.slice(2);
const out = (s) => { console.log(typeof s === "string" ? s : JSON.stringify(s)); process.exit(0); };
if (a[0] === "api" && a.includes("--method")) { appendFileSync(join(import.meta.dir, "calls.log"), JSON.stringify(a) + "\\n"); if (w.postFails && a[3].endsWith(w.postFails)) { console.error(w.postError ?? "HTTP 403"); process.exit(1); } out("{}"); }
const path = a[1];
// What ci-stall-report.ts reads for a rerun: the pull requests of the commit, a job, the watchdog's check runs, a job's log.
if (path.endsWith("/pulls")) out((w.pulls ?? []).join("\\n"));
if (path.includes("/check-runs?")) out(w.checkRuns ?? []);
const d = path.match(/actions\\/jobs\\/(\\d+)(\\/logs)?$/);
if (d && d[2]) { const l = (w.logs ?? {})[d[1]]; if (l === undefined) { console.error("HTTP 404"); process.exit(1); } out(l); }
if (d) out((w.details ?? {})[d[1]] ?? { html_url: "https://github.com/x/y/actions/runs/1/job/" + d[1], started_at: "2026-01-01T00:00:00Z", completed_at: "2026-01-01T01:00:00Z", steps: [] });
if (path.includes("/git/ref/heads/")) out(w.tip);
// The run itself (what is its attempt and state now), the week's CI runs and their attempts' jobs (the macOS no-runner count).
if (/actions\\/runs\\/4242$/.test(path)) out(w.run ?? { run_attempt: 1, status: "completed" });
if (path.includes("/workflows/ci.yml/runs")) out((w.week ?? []).map((r) => JSON.stringify(r)).join("\\n"));
const wj = path.match(/runs\\/(\\d+)\\/attempts\\/(\\d+)\\/jobs/);
if (wj && (w.weekJobs ?? {})[wj[1] + "/" + wj[2]]) out(w.weekJobs[wj[1] + "/" + wj[2]].map((j) => JSON.stringify(j)).join("\\n"));
if (path.includes("/runs/4242/") && /\\/jobs(\\?|$)/.test(path)) out(w.jobs.map((j) => JSON.stringify({ id: j.id, name: j.name, conclusion: j.conclusion, steps: j.steps ?? 0 })).join("\\n"));
const m = path.match(/check-runs\\/(\\d+)\\/annotations/);
if (m) out(w.jobs.find((j) => String(j.id) === m[1]).failures);
console.error("unexpected gh " + a.join(" ")); process.exit(1);
`;

const HEAD = "a".repeat(40);
const jobs = (...ids: number[]) =>
  [
    { id: 11, ...win() },
    { id: 12, ...green },
    { id: 13, ...aggregate },
    { id: 14, ...realFailure },
    { id: 15, ...mac({ name: "Rust (macOS arm64)" }) },
  ].filter((j) => ids.includes(j.id));

function cli(w: { tip?: string; jobs: object[]; pulls?: number[]; checkRuns?: object[]; logs?: Record<string, string>; details?: Record<string, object>; postFails?: string; postError?: string; run?: object; week?: object[]; weekJobs?: Record<string, object[]> }, env: Record<string, string> = {}, args: string[] = []) {
  const dir = mkdtempSync(join(tmpdir(), "rerun-lost-"));
  writeFileSync(join(dir, "gh.mjs"), FAKE_GH);
  writeFileSync(join(dir, "world.json"), JSON.stringify({ ...w, tip: w.tip ?? HEAD }));
  const p = Bun.spawnSync([process.execPath, join(import.meta.dir, "ci-rerun-lost.ts"), ...args], {
    env: {
      ...process.env,
      GH: join(dir, "gh.mjs"),
      GH_REPO: "codeatlasdev/atlas",
      RUN_ID: "4242",
      RUN_ATTEMPT: "1",
      RUN_CONCLUSION: "failure",
      HEAD_REPO: "codeatlasdev/atlas",
      HEAD_BRANCH: "ci/branch",
      HEAD_SHA: HEAD,
      ...env,
    },
  });
  const log = join(dir, "calls.log");
  return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString(), calls: existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").map((l) => (JSON.parse(l) as string[]).join(" ")) : [], posts: existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").map((l) => JSON.parse(l) as string[]) : [] };
}

describe("ci-rerun-lost.ts", () => {
  test("only a lost runner: POSTs rerun-failed-jobs for that run, once", () => {
    const r = cli({ jobs: jobs(11, 12, 13) });
    expect(r.code).toBe(0);
    expect(r.out).toMatch(/run 4242 attempt 1: rerun: runner lost: Rust \(Windows/);
    // The rerun, then the line for the tracking issue (this commit belongs to no pull request, so nothing to comment on).
    expect(r.calls.map((c) => c.split(" -f ")[0])).toEqual([
      "api --method POST repos/codeatlasdev/atlas/actions/runs/4242/rerun-failed-jobs",
      "api --method POST repos/codeatlasdev/atlas/issues/520/comments",
    ]);
  });

  test("only 'not acquired' (job ended cancelled): POSTs the rerun too", () => {
    const r = cli({ jobs: jobs(15, 12, 13) });
    expect(r.out).toMatch(/attempt 1: rerun: no runner was available: Rust \(macOS arm64\)/);
    expect(r.calls).toEqual(["api --method POST repos/codeatlasdev/atlas/actions/runs/4242/rerun-failed-jobs"]);
  });

  // 2026-12-23: a red Linux test and a macOS job no runner took left the pull request with no macOS verdict at all.
  test("'not acquired' next to a real failure: reruns that one job, never the failed ones", () => {
    const r = cli({ jobs: jobs(15, 14, 13) });
    expect(r.code).toBe(0);
    expect(r.calls).toEqual(["api --method POST repos/codeatlasdev/atlas/actions/jobs/15/rerun"]);
  });

  test("--dry-run says so and POSTs nothing", () => {
    const r = cli({ jobs: jobs(11, 12, 13) }, {}, ["--dry-run"]);
    expect(r.out).toMatch(/: rerun: runner lost/);
    expect(r.calls).toEqual([]);
  });

  test("a real failure in the same run: no POST", () => {
    const r = cli({ jobs: jobs(11, 12, 13, 14) });
    expect(r.code).toBe(0);
    expect(r.out).toMatch(/no rerun: a real failure.*Rust \(macOS\)/);
    expect(r.calls).toEqual([]);
  });

  test("attempt 3: no POST", () => {
    const r = cli({ jobs: jobs(11, 12, 13) }, { RUN_ATTEMPT: "3" });
    expect(r.out).toMatch(/attempt 3 of 3/);
    expect(r.calls).toEqual([]);
  });

  test("a cancelled run: no POST", () => {
    const r = cli({ jobs: jobs(11, 12, 13) }, { RUN_CONCLUSION: "cancelled" });
    expect(r.out).toMatch(/concluded cancelled/);
    expect(r.calls).toEqual([]);
  });

  test("the branch moved on (a newer push): no POST", () => {
    const r = cli({ jobs: jobs(11, 12, 13), tip: "b".repeat(40) });
    expect(r.out).toMatch(/no longer the tip/);
    expect(r.calls).toEqual([]);
  });

  test("a branch name that is not a plain ref name is never passed to gh: no POST", () => {
    const r = cli({ jobs: jobs(11, 12, 13) }, { HEAD_BRANCH: "x; rm -rf /" });
    expect(r.out).toMatch(/no longer the tip/);
    expect(r.calls).toEqual([]);
  });

  // Run 50832249309 (main, 2026-12-21): attempt 1 failed at 15:36:15 and attempt 2 started at 15:36:26, from someone else, before this
  // workflow's POST at 15:36:32, which GitHub refused with 403 "This workflow is already running": 5 reds of this workflow.
  test("a rerun someone else already started (HTTP 403 'already running', the run is on attempt 2): not a failure", () => {
    const r = cli({ jobs: jobs(15, 12, 13), postFails: "/rerun-failed-jobs", postError: "gh: This workflow is already running (HTTP 403)", run: { run_attempt: 2, status: "in_progress" } });
    expect(r.code).toBe(0);
    expect(r.out).toMatch(/already rerun by someone else \(now attempt 2, in_progress\)/);
    expect(r.err).not.toContain("already running");
  });

  test("a 403 while the run is still on the attempt that failed and is completed is a real error: the exit code says it", () => {
    const r = cli({ jobs: jobs(15, 12, 13), postFails: "/rerun-failed-jobs", postError: "gh: Resource not accessible by integration (HTTP 403)", run: { run_attempt: 1, status: "completed" } });
    expect(r.code).toBe(1);
    expect(r.err).toContain("Resource not accessible by integration");
  });

  test("a stall report still goes out when someone else started the rerun", () => {
    const r = cli({ jobs: jobs(11, 12, 13), postFails: "/rerun-failed-jobs", run: { run_attempt: 2, status: "in_progress" } });
    expect(r.code).toBe(0);
    expect(r.posts.map((p) => p[3])).toContain("repos/codeatlasdev/atlas/issues/520/comments");
  });

  test("a malformed run id is a usage error (exit 2), nothing runs", () => {
    const r = cli({ jobs: jobs(11) }, { RUN_ID: "1; echo hi" });
    expect(r.code).toBe(2);
    expect(r.err).toMatch(/RUN_ID is missing or malformed/);
    expect(r.calls).toEqual([]);
  });
});

// #1424: how many macOS jobs lost their runner, in this attempt and in the last 7 days, printed on every run of the workflow.
describe("ci-rerun-lost.ts counts the macOS jobs that got no runner", () => {
  const macCancel = { name: "Rust (macOS)", conclusion: "cancelled", steps: 0 };
  const week = [
    { id: 900, attempt: 2, conclusion: "success" }, // attempt 1 lost its macOS runner, attempt 2 passed
    { id: 901, attempt: 1, conclusion: "failure" }, // a real failure, macOS ran
    { id: 902, attempt: 1, conclusion: "cancelled" }, // superseded by a push: its queued macOS job ends cancelled with zero steps too
    { id: 903, attempt: 3, conclusion: "failure" }, // two attempts lost, the last one failed for real
  ];
  const weekJobs = {
    "900/1": [macCancel, { name: "Rust (Linux)", conclusion: "success", steps: 9 }],
    "900/2": [{ name: "Rust (macOS)", conclusion: "success", steps: 8 }],
    "901/1": [{ name: "Rust (macOS)", conclusion: "failure", steps: 8 }],
    "903/1": [macCancel],
    "903/2": [macCancel, { name: "Rust (Windows, full workspace)", conclusion: "cancelled", steps: 0 }],
    "903/3": [{ name: "Rust (macOS)", conclusion: "failure", steps: 8 }],
  };

  test("this attempt's count and the week's, from zero-step cancelled macOS jobs of failed or rerun runs", () => {
    const r = cli({ jobs: [{ id: 15, ...mac(), steps: 0 }, { id: 13, ...aggregate }], week, weekJobs });
    expect(r.code).toBe(0);
    expect(r.out).toContain("macOS no-runner cancels: 1 in this attempt (Rust (macOS))");
    expect(r.out).toContain("macOS no-runner cancels: 3 in the last 7 days, in 2 of 3 failed or rerun CI runs");
  });

  test("a run with none says 0 and reads no other run", () => {
    const r = cli({ jobs: jobs(11, 12, 13), week: [{ id: 999, attempt: 1, conclusion: "failure" }], weekJobs: {} });
    expect(r.out).toContain("macOS no-runner cancels: 0 in this attempt");
    expect(r.out).not.toContain("in the last 7 days");
  });

  test("a week that cannot be read is said on stderr and never fails the step or undoes the rerun", () => {
    const r = cli({ jobs: [{ id: 15, ...mac(), steps: 0 }, { id: 13, ...aggregate }], week: [{ id: 900, attempt: 1, conclusion: "failure" }], weekJobs: {} });
    expect(r.posts.map((p) => p[3])).toEqual(["repos/codeatlasdev/atlas/actions/runs/4242/rerun-failed-jobs"]);
    expect(r.err).toContain("could not count the week");
    expect(r.code).toBe(0);
  });
});

// A rerun must not hide a hang (#520): each rerun of a lost, stalled or mirror job is said on the pull request, labelled, and
// added to the tracking issue. The inputs are the recorded real ones: the watchdog's check run of run 44366063379 (a Windows
// runner lost 5 min into the tests; its log is gone) and the log tail of run 44413383839 (a job ended at its time limit).
describe("ci-rerun-lost.ts makes a rerun visible", () => {
  const fixture = (f: string) => readFileSync(join(import.meta.dir, "fixtures/ci-stall", f), "utf8");
  const telemetry = JSON.parse(fixture("telemetry-44366063379.json"));
  const checkRun = { name: telemetry.name, html_url: telemetry.html_url, started_at: telemetry.started_at, output: { text: telemetry.output.text } };
  const lostJob = { id: 11, ...win(), conclusion: "failure" };
  const detail = { html_url: "https://github.com/codeatlasdev/atlas/actions/runs/44366063379/job/135020119440", started_at: "2026-11-18T18:06:55Z", completed_at: "2026-11-18T18:59:55Z", steps: [{ name: "Test", status: "in_progress", conclusion: null }] };
  const world = { jobs: [lostJob, { id: 13, ...aggregate }], pulls: [602], checkRuns: [checkRun], details: { "11": detail } };
  const body = (post: string[]) => post[5].replace(/^body=/, "");

  test("a lost Windows runner: a comment with the job, the kind and the tests running at the last sample, the label, one line in #520", () => {
    const r = cli(world);
    expect(r.code).toBe(0);
    expect(r.posts.map((p) => p[3])).toEqual([
      "repos/codeatlasdev/atlas/actions/runs/4242/rerun-failed-jobs",
      "repos/codeatlasdev/atlas/issues/602/comments",
      "repos/codeatlasdev/atlas/issues/602/labels",
      "repos/codeatlasdev/atlas/issues/520/comments",
    ]);
    const comment = body(r.posts[1]);
    expect(comment).toContain(`[Rust (Windows, full workspace)](${detail.html_url}): the runner was lost (\`lost\`)`);
    expect(comment).toContain("step when it ended: Test");
    expect(comment).toContain("(18:15:43 UTC, nextest 2509/3199");
    expect(comment).toContain("atlas_host crew::telegram::tests::five_wrong_codes_kill_the_link_code_even_for_the_right_one (14s), scrollback_memory a_wide_terminal_stays_inside_the_scrollback_byte_budget (7s)");
    expect(comment).not.toContain("last log lines"); // the log of a lost runner is gone
    expect(r.posts[2].slice(4)).toEqual(["-f", `labels[]=${LABEL}`]);
    const line = body(r.posts[3]);
    expect(line.split("\n")).toHaveLength(1);
    expect(line).toContain(`#602, run 4242 attempt 1: [Rust (Windows, full workspace)](${detail.html_url}) \`lost\`, step Test, tests running: atlas_host crew::telegram::tests::five_wrong_codes`);
  });

  test("a job ended at its time limit: kind stalled, and the tail of its log says where it was", () => {
    const stalledJob = { id: 11, ...win({ conclusion: "cancelled", failures: ["The job has exceeded the maximum execution time of 30m0s", "The operation was canceled."] }) };
    const r = cli({ ...world, jobs: [stalledJob, { id: 13, ...aggregate }], logs: { "11": fixture("job-log-tail-44413383839.txt") } });
    const comment = body(r.posts[1]);
    expect(comment).toContain("the runner stalled until the job's time limit (`stalled`)");
    expect(comment).toContain("last log lines: `bootstrap channel selection: 76 passed, 0 failed` / `labels.yml: 37 labels, names unique, colors and descriptions valid` / `sync-labels.sh --dry-run: 37 commands, all --force`");
  });

  test("the watchdog's check run of another attempt is not this job's", () => {
    const r = cli({ ...world, checkRuns: [{ ...checkRun, started_at: "2026-11-18T10:00:00Z" }] });
    expect(body(r.posts[1])).not.toContain("tests running at the last sample");
    expect(body(r.posts[3])).toContain("tests running: none known");
  });

  test("a mirror stall on a Linux job is reported too, without a watchdog", () => {
    const mirrorJob = { id: 11, name: "Rust (Linux)", conclusion: "failure", failures: ["ci-apt: the apt mirror is too slow or down (two rounds ran out of time); rerun the job", "Process completed with exit code 1."] };
    const r = cli({ ...world, jobs: [mirrorJob, { id: 13, ...aggregate }] });
    expect(body(r.posts[1])).toContain("the apt mirror stalled (`mirror`)");
  });

  test("'no runner was available' alone is not a hang: it reruns and says nothing", () => {
    const r = cli({ jobs: jobs(15, 12, 13), pulls: [602] });
    expect(r.posts.map((p) => p[3])).toEqual(["repos/codeatlasdev/atlas/actions/runs/4242/rerun-failed-jobs"]);
  });

  test("no rerun, nothing said", () => {
    const r = cli({ ...world, jobs: [lostJob, { id: 14, ...realFailure }, { id: 13, ...aggregate }] });
    expect(r.posts).toEqual([]);
  });

  test("a comment that cannot be posted never undoes the rerun: it is requested first, the failure is the exit code", () => {
    const r = cli({ ...world, postFails: "/issues/602/comments" });
    expect(r.posts[0][3]).toContain("rerun-failed-jobs");
    expect(r.code).toBe(1);
    expect(r.err).toContain("could not report the rerun: comment on #602");
    expect(r.posts.map((p) => p[3])).toContain("repos/codeatlasdev/atlas/issues/520/comments"); // the rest still goes out
  });

  test("--dry-run prints what it would say and posts nothing", () => {
    const r = cli(world, {}, ["--dry-run"]);
    expect(r.posts).toEqual([]);
    expect(r.out).toContain("--dry-run: comment on #602 and on #520");
    expect(r.out).toContain("five_wrong_codes");
  });
});

