// `bun run pr:merge` end to end against a fake `gh` (GH=…): the decision table is in pr-merge-decide.test.ts; here
// the CLI proves it reads the right API answers, never calls `gh pr merge` when it refuses or in a dry run, and
// calls it with exactly the guarded arguments when it merges.
import { expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const SHA = "a".repeat(40);
const script = join(import.meta.dir, "pr-merge.ts");

// A fake `gh` every OS can run: a JS file (GH=<it> makes pr-merge.ts run it through Bun) answering from world.json.
const FAKE_GH = `
import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const w = JSON.parse(readFileSync(join(import.meta.dir, "world.json"), "utf8"));
const a = process.argv.slice(2);
const out = (s) => { console.log(typeof s === "string" ? s : JSON.stringify(s)); process.exit(0); };
if (a[0] === "repo") out("codeatlasdev/atlas");
const log = (v) => appendFileSync(join(import.meta.dir, "writes.jsonl"), JSON.stringify(v) + "\\n");
if (a[0] === "pr" && (a[1] === "edit" || a[1] === "comment")) { log([a[1], a[3], a[4]]); process.exit(0); }
if (a[0] === "api" && a[1] === "graphql") {
  const query = a.find((x) => x.startsWith("query="));
  if (query.startsWith("query=query")) out({ mergeable: "MERGEABLE", mergeQueueEntry: w.entry ?? null });
  const counter = join(import.meta.dir, "refused");
  const seen = existsSync(counter) ? Number(readFileSync(counter, "utf8")) : 0;
  if (seen < (w.refusals ?? 0)) { writeFileSync(counter, String(seen + 1)); console.error("Required status check Signed-off-by is expected"); process.exit(1); }
  log(["enqueue", ...a.filter((x) => x.startsWith("id=") || x.startsWith("oid="))]);
  out(1);
}
if (a[0] === "pr" && a[1] === "view") out(a[4].startsWith("number") ? w.pr : "c".repeat(40));
if (a[0] === "pr" && a[1] === "merge") { writeFileSync(join(import.meta.dir, "merge.json"), JSON.stringify(a)); process.exit(0); }
if (a[0] === "api") {
  const path = a[1];
  if (path === "user") out("mvilacad");
  if (path.includes("/compare/main...")) out(String(w.behind));
  if (path.includes("/git/ref/heads/fix/click")) out(w.tip);
  if (path.includes("/actions/workflows/ci.yml/runs")) out(w.runs);
  // Paginated endpoints: --paginate returns every page, without it only the first (so a missing flag loses checks).
  const pages = (list) => out((a.includes("--paginate") ? list.flat() : list[0] ?? []).map((x) => JSON.stringify(x)).join("\\n"));
  if (/\\/commits\\/[0-9a-f]+\\/check-runs/.test(path)) pages(w.checkPages);
  if (/\\/commits\\/[0-9a-f]+\\/status/.test(path)) pages(w.statusPages);
  if (/\\/actions\\/runs\\?head_sha=/.test(path)) pages(w.workflowRunPages);
  if (/\\/rules\\/branches\\/main$/.test(path)) {
    if (w.rulesFail) { console.error("Not Found (HTTP 404)"); process.exit(1); }
    out([{ type: "required_status_checks", contexts: w.required }, ...(w.queue ? [{ type: "merge_queue", contexts: [] }] : [])].map((r) => JSON.stringify(r)).join("\\n"));
  }
  if (path === "repos/codeatlasdev/atlas") out("PR_TITLE PR_BODY");
  if (path.endsWith("/jobs")) out(w.jobs.map((j) => JSON.stringify({ id: j.id, name: j.name, conclusion: j.conclusion })).join("\\n"));
  const m = path.match(/check-runs\\/(\\d+)\\/annotations/);
  if (m) out(w.jobs.find((j) => String(j.id) === m[1]).failures);
  if (path.includes("/teams/atlas-maintainers/memberships/")) {
    if (w.maintainer) out("active");
    console.error("Not Found (HTTP 404)"); process.exit(1);
  }
}
console.error("unexpected gh " + a.join(" ")); process.exit(1);
`;

type Job = { id: number; name: string; conclusion: string; failures: string[] };
type Check = { id: number; name: string; status: string; conclusion: string | null; suite: number; url: string };
type World = { checkPages?: Check[][]; statusPages?: { context: string; state: string; url: string }[][]; workflowRunPages?: { id: number; path: string; suite: number }[][]; required?: string[]; rulesFail?: boolean; behind?: number; tip?: string; runs?: object[]; maintainer?: boolean; linked?: number[]; title?: string; jobs?: Job[]; queue?: boolean; entry?: { position: number }; body?: string; refusals?: number };

function cli(w: World, args: string[]) {
  const dir = mkdtempSync(join(tmpdir(), "pr-merge-"));
  const pr = {
    number: 7,
    id: "PR_7",
    body: w.body ?? "What the author wrote.",
    title: w.title ?? "fix(desktop): the click is delivered",
    state: "OPEN",
    isDraft: false,
    headRefName: "fix/click",
    headRefOid: SHA,
    baseRefName: "main",
    headRepository: { name: "atlas" },
    headRepositoryOwner: { login: "codeatlasdev" },
    closingIssuesReferences: (w.linked ?? [501, 504]).map((n) => ({ number: n, repository: { name: "atlas", owner: { login: "codeatlasdev" } } })),
  };
  const runs = w.runs ?? [{ headSha: SHA, status: "completed", conclusion: "success", createdAt: "2026-11-16T10:00:00Z", url: "https://x/1" }];
  writeFileSync(join(dir, "gh.mjs"), FAKE_GH);
  writeFileSync(
    join(dir, "world.json"),
    JSON.stringify({ pr: JSON.stringify(pr), behind: w.behind ?? 0, tip: w.tip ?? SHA, runs: JSON.stringify(runs), maintainer: w.maintainer !== false, jobs: w.jobs ?? [],
      checkPages: w.checkPages ?? [[]], statusPages: w.statusPages ?? [[]], workflowRunPages: w.workflowRunPages ?? [[]], required: w.required ?? [], rulesFail: w.rulesFail === true, queue: w.queue === true, entry: w.entry, refusals: w.refusals }),
  );
  const gitconfig = join(dir, "gitconfig");
  writeFileSync(gitconfig, "[user]\n\tname = Matheus\n\temail = matheus@codeatlas.com.br\n");
  const p = Bun.spawnSync([process.execPath, script, "7", "--json", ...args], {
    cwd: dir,
    env: { ...process.env, PR_MERGE_POLL_MS: "1", GH: join(dir, "gh.mjs"), GIT_CONFIG_GLOBAL: gitconfig, GIT_CONFIG_SYSTEM: "/dev/null" },
  });
  const log = join(dir, "merge.json");
  const merged: string[] | null = existsSync(log) ? JSON.parse(readFileSync(log, "utf8")) : null;
  const writesLog = join(dir, "writes.jsonl");
  const writes: string[][] = existsSync(writesLog) ? readFileSync(writesLog, "utf8").trim().split("\n").map((l) => JSON.parse(l)) : [];
  return { writes, code: p.exitCode, out: JSON.parse(p.stdout.toString() || "{}"), err: p.stderr.toString(), merged };
}

const body = "Closes #501\nCloses #504\n\nSigned-off-by: Matheus <matheus@codeatlas.com.br>";

test("--dry-run on a mergeable PR prints the decision and body and merges nothing", () => {
  const r = cli({}, ["--dry-run"]);
  expect(r.code).toBe(0);
  expect(r.out).toEqual({
    pr: 7,
    decision: "merge",
    reasons: [],
    subject: "fix(desktop): the click is delivered (#7)",
    body,
  });
  expect(r.merged).toBeNull();
});

test("a mergeable PR is merged with --squash --admin --match-head-commit <head>, the composed subject and body", () => {
  const r = cli({}, []);
  expect(r.code).toBe(0);
  expect(r.out.mergedSha).toBe("c".repeat(40));
  expect(r.merged).toEqual([
    "pr", "merge", "7", "--squash", "--admin", "--match-head-commit", SHA,
    "--subject", "fix(desktop): the click is delivered (#7)", "--body", body,
  ]);
});

test("a PR with no linked issues merges with only the sign-off in the body", () => {
  const r = cli({ linked: [] }, ["--dry-run"]);
  expect(r.out.body).toBe("Signed-off-by: Matheus <matheus@codeatlas.com.br>");
});

test.each<[string, World, RegExp]>([
  ["behind main", { behind: 2 }, /2 commit\(s\) behind main/],
  ["red CI", { runs: [{ headSha: SHA, status: "completed", conclusion: "failure", createdAt: "2026-11-16T10:00:00Z", url: "u" }] }, /concluded failure/],
  ["only an older head went green", { runs: [{ headSha: "b".repeat(40), status: "completed", conclusion: "success", createdAt: "2026-11-16T10:00:00Z", url: "u" }] }, /no CI run for head/],
  ["head is not the branch tip", { tip: "d".repeat(40) }, /not the tip of fix\/click/],
  ["bad title", { title: "fixed the click" }, /not a conventional/],
  ["not a maintainer", { maintainer: false }, /not an active member of atlas-maintainers/],
])("refuses and never calls gh pr merge: %s", (_n, w, reason) => {
  const r = cli(w, []);
  expect(r.code).toBe(1);
  expect(r.out.decision).toBe("refuse");
  expect(r.out.reasons.join("\n")).toMatch(reason);
  expect(r.merged).toBeNull();
});

// Issue #520: a red run whose only failures are infrastructure (a lost runner, no runner available) is a rerun to wait for,
// not a fix to make. The CLI reads the failed jobs' annotations to tell (jobs 11 lost, 12 green, 13 the aggregate, 14 a real failure, 15 not acquired).
const LOST_MSG = "The hosted runner lost communication with the server. Anything in your workflow ...";
const red = (attempt: number) => [{ id: 99, attempt, headSha: SHA, status: "completed", conclusion: "failure", createdAt: "2026-11-16T10:00:00Z", url: "https://x/99" }];
const lostJob: Job = { id: 11, name: "Rust (Windows, full workspace)", conclusion: "failure", failures: [LOST_MSG] };
const greenJob: Job = { id: 12, name: "Rust (Linux)", conclusion: "success", failures: [] };
const aggregateJob: Job = { id: 13, name: "CI", conclusion: "failure", failures: [] };
const realJob: Job = { id: 14, name: "Rust (macOS)", conclusion: "failure", failures: ["Process completed with exit code 100."] };
const notAcquiredJob: Job = { id: 15, name: "Rust (macOS arm64)", conclusion: "cancelled", failures: ["The job was not acquired by Runner of type hosted even after multiple attempts"] };

test.each<[string, World, RegExp]>([
  ["only a lost runner, attempt 1", { runs: red(1), jobs: [lostJob, greenJob, aggregateJob] }, /runner lost, rerun pending \(attempt 1 of 3/],
  ["only a lost runner, attempt 3", { runs: red(3), jobs: [lostJob, greenJob, aggregateJob] }, /on every attempt \(3 of 3\): no rerun is pending/],
  ["a lost runner and a real failure", { runs: red(1), jobs: [lostJob, realJob, aggregateJob] }, /concluded failure: fix it and push/],
  ["only no runner available (job cancelled), attempt 1", { runs: red(1), jobs: [notAcquiredJob, greenJob, aggregateJob] }, /no runner was available, rerun pending \(attempt 1 of 3/],
  ["no runner available and a real failure", { runs: red(1), jobs: [notAcquiredJob, realJob, aggregateJob] }, /concluded failure: fix it and push/],
  ["lost and no runner available", { runs: red(1), jobs: [lostJob, notAcquiredJob, aggregateJob] }, /runner lost and no runner was available, rerun pending/],
])("a red CI run is told apart by its jobs' annotations: %s", (_n, w, reason) => {
  const r = cli(w, ["--dry-run"]);
  expect(r.code).toBe(1);
  expect(r.out.reasons.join("\n")).toMatch(reason);
  expect(r.merged).toBeNull();
});

// Issue #1024: every check of the head. The fake serves two pages of check runs, a commit status and the ruleset's
// required contexts; page 2 holds the check that matters, so a call without --paginate sees a green head.
const suite = (path: string, id: number) => ({ id: 900 + id, path: `.github/workflows/${path}`, suite: id });
const cr = (id: number, name: string, suiteId: number, status = "completed", conclusion: string | null = "success"): Check => ({ id, name, status, conclusion, suite: suiteId, url: `https://x/job/${id}` });
const workflows = [[suite("ci.yml", 1)], [suite("pr.yml", 2), suite("crew-e2e.yml", 3)]];
const green = [[cr(11, "CI", 1), cr(12, "Rust (Linux)", 1)], [cr(13, "Signed-off-by", 2), cr(14, "Conventional title", 2)]];
const required = ["CI", "Signed-off-by", "Conventional title"];

test("every check of the head is read, across pages, with commit statuses and the ruleset's required contexts", () => {
  const r = cli({ checkPages: green, workflowRunPages: workflows, required }, ["--dry-run"]);
  expect(r.err).toBe("");
  expect(r.out.reasons).toEqual([]);
  expect(r.code).toBe(0);
});

test.each<[string, World, RegExp]>([
  ["a pending pr.yml check on page 2 (#1389)", { checkPages: [green[0], [cr(13, "Signed-off-by", 2, "in_progress", null), green[1][1]]] }, /check Signed-off-by \(pr\.yml\) is in_progress: wait for it to finish/],
  ["a failed path-filtered workflow", { checkPages: [...green, [cr(21, "Scenarios A to H", 3, "completed", "failure")]] }, /check Scenarios A to H \(crew-e2e\.yml\) concluded failure: fix it and push \(`gh run view --log-failed 903`/],
  ["a pending commit status", { statusPages: [[{ context: "ci/legacy", state: "pending", url: "https://x/s" }]] }, /check ci\/legacy is in_progress: wait/],
  ["a failed commit status", { statusPages: [[], [{ context: "ci/legacy", state: "error", url: "https://x/s" }]] }, /check ci\/legacy concluded failure/],
  ["a required check that has not run", { checkPages: [green[0], [green[1][1]]], required }, /required check Signed-off-by has not run on aaaaaaaa/],
  ["a ruleset that cannot be read", { rulesFail: true }, /rules\/branches\/main .*failed: Not Found/],
])("refuses and never calls gh pr merge: %s", (_n, w, reason) => {
  const r = cli({ workflowRunPages: workflows, checkPages: green, required, ...w }, []);
  expect(r.code).toBe(1);
  expect(r.out.reasons.join("\n")).toMatch(reason);
  expect(r.merged).toBeNull();
});

test("a check cancelled by a newer run of the same workflow that went green does not block", () => {
  const w = { workflowRunPages: [[...workflows[0], ...workflows[1], { id: 77, path: ".github/workflows/pr.yml", suite: 5 }]], required };
  const r = cli({ ...w, checkPages: [[...green[0], cr(10, "Signed-off-by", 5, "completed", "cancelled")], [cr(13, "Signed-off-by", 2), green[1][1]]] }, ["--dry-run"]);
  expect(r.out.reasons).toEqual([]);
});

test("bad usage exits 2", () => {
  const p = Bun.spawnSync([process.execPath, script, "--nope"]);
  expect(p.exitCode).toBe(2);
});

test("a gh that cannot be spawned is a JSON refusal on stdout, not silence", () => {
  const p = Bun.spawnSync([process.execPath, script, "7", "--dry-run", "--json"], { env: { ...process.env, GH: join(tmpdir(), "no-such-gh-binary") } });
  const out = JSON.parse(p.stdout.toString());
  expect(p.exitCode).toBe(1);
  expect(out.decision).toBe("refuse");
  expect(out.reasons[0]).toContain("cannot run");
});

// A base branch whose rules include a merge queue: pr:merge puts the pull request in it instead of merging.
test("queue: --dry-run says enqueue, behind main included, and writes nothing", () => {
  const r = cli({ queue: true, behind: 3 }, ["--dry-run"]);
  expect(r.out).toMatchObject({ decision: "enqueue", reasons: [], body });
  expect(r.code).toBe(0);
  expect([r.writes, r.merged]).toEqual([[], null]);
});

test("queue: the squash body goes into the pull request (the description kept in a comment), then it is queued at that head", () => {
  const r = cli({ queue: true }, []);
  expect(r.code).toBe(0);
  expect(r.writes.map((w) => w[0])).toEqual(["comment", "edit", "enqueue"]);
  expect(r.writes[0]).toEqual(["comment", "--body", expect.stringContaining("What the author wrote.")]);
  expect(r.writes[1]).toEqual(["edit", "--body", body]);
  expect(r.writes[2]).toEqual(["enqueue", "id=PR_7", `oid=${SHA}`]);
  expect(r.merged).toBeNull();
});

test("queue: a body already written is not written again, and the refusal of a check still running is retried", () => {
  const same = cli({ queue: true, body }, []);
  expect(same.writes.map((w) => w[0])).toEqual(["enqueue"]);
  const edited = cli({ queue: true, refusals: 2 }, []);
  expect(edited.out.decision).toBe("enqueue");
  expect(edited.writes.at(-1)?.[0]).toBe("enqueue");
});

test("queue: what GitHub still refuses is a refusal with its words", () => {
  const r = cli({ queue: true, body, refusals: 1 }, []);
  expect(r.code).toBe(1);
  expect(r.out.reasons.join()).toContain("Required status check Signed-off-by is expected");
});

test("queue: an entry already there is left alone", () => {
  const r = cli({ queue: true, entry: { position: 1 } }, []);
  expect(r.out.decision).toBe("queued");
  expect(r.code).toBe(0);
  expect(r.writes).toEqual([]);
});
