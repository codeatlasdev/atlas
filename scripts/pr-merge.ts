// bun run pr:merge <pr> [--subject <s>] [--dry-run] [--json]
// The one way a maintainer (or an agent a maintainer runs) squash-merges a pull request. It refuses unless the
// branch is not behind its base, the PR head is the tip of its branch, the CI run of that exact head concluded
// success, every other check run and commit status of that head is done and green (a required check that never
// ran is a refusal; issue #1024), and the title is conventional; the squash body is written from the PR's `closingIssuesReferences`
// (never typed) plus the maintainer's Signed-off-by. Merging uses the ruleset bypass, so only an active member of
// `atlas-maintainers` gets that far; everyone else gets the decision and no merge.
//
// --json prints {pr, decision: "merge"|"refuse", reasons[], subject, body, mergedSha?}. Exit 0: merged (or, with
// --dry-run, would merge), 1: refused, 2: bad usage. Why: scripts/pr-closes.ts. How a maintainer uses it:
// CONTRIBUTING.md "Pull request flow and who merges". `GH` replaces the gh binary (tests; see gh.ts).
import { ghCommand, ghOut, run } from "./gh";
import { fetchJobs, infraOnly } from "./ci-lost-runner";
import { localProof } from "./checks/proof";
import { CI_OFF, type Check, type Facts, decide, runFor } from "./pr-merge-decide";

const gh = ghCommand();

type PrView = {
  number: number;
  title: string;
  state: string;
  isDraft: boolean;
  headRefName: string;
  headRefOid: string;
  baseRefName: string;
  headRepository: { name: string } | null;
  headRepositoryOwner: { login: string } | null;
  closingIssuesReferences: { number: number; repository: { name: string; owner: { login: string } } }[];
};

/** The JSON lines `gh api --paginate --jq '<expr yielding one object per item>'` printed, one per line. */
async function lines<T>(path: string, expr: string): Promise<T[]> {
  const out = await ghOut("api", path, "--paginate", "--jq", expr);
  return out.split("\n").filter(Boolean).map((l) => JSON.parse(l));
}

const STATUS: Record<string, Pick<Check, "status" | "conclusion">> = {
  success: { status: "completed", conclusion: "success" },
  pending: { status: "in_progress", conclusion: null },
  failure: { status: "completed", conclusion: "failure" },
  error: { status: "completed", conclusion: "failure" },
};

/** Every check run (with the workflow file that made it) and commit status of exactly this sha. */
async function checksOf(repo: string, sha: string): Promise<Check[]> {
  const [runs, workflows, statuses] = await Promise.all([
    // filter=all: the default keeps only the latest run per name, which would hide a cancelled run from checkReasons' rule.
    lines<{ id: number; name: string; status: string; conclusion: string | null; suite: number; url: string }>(
      `repos/${repo}/commits/${sha}/check-runs?filter=all&per_page=100`,
      ".check_runs[] | {id, name, status, conclusion, suite: .check_suite.id, url: .html_url}",
    ),
    lines<{ id: number; path: string; suite: number }>(
      `repos/${repo}/actions/runs?head_sha=${sha}&per_page=100`,
      ".workflow_runs[] | {id, path, suite: .check_suite_id}",
    ),
    lines<{ context: string; state: string; url: string }>(
      `repos/${repo}/commits/${sha}/status?per_page=100`,
      ".statuses[] | {context, state, url: .target_url}",
    ),
  ]);
  const bySuite = new Map(workflows.map((w) => [w.suite, w]));
  const checks: Check[] = runs.map((r) => {
    const w = bySuite.get(r.suite);
    return { id: r.id, name: r.name, workflow: w?.path.split("/").pop(), runId: w?.id, status: r.status, conclusion: r.conclusion, url: r.url };
  });
  for (const s of statuses) {
    checks.push({ name: s.context, ...(STATUS[s.state] ?? { status: "completed", conclusion: s.state }), url: s.url ?? "" });
  }
  return checks;
}

/** The contexts the base branch's ruleset requires (a failed read throws: no list, no merge). */
async function requiredOf(repo: string, base: string): Promise<string[]> {
  const contexts = await lines<string>(
    `repos/${repo}/rules/branches/${base}`,
    '.[] | select(.type == "required_status_checks") | .parameters.required_status_checks[].context | tojson',
  );
  return [...new Set(contexts)];
}

async function facts(n: number, subject: string | undefined): Promise<Facts> {
  const repo = await ghOut("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner");
  const owner = repo.split("/")[0];
  const pr: PrView = JSON.parse(
    await ghOut(
      "pr",
      "view",
      String(n),
      "--json",
      "number,title,state,isDraft,headRefName,headRefOid,baseRefName,headRepository,headRepositoryOwner,closingIssuesReferences",
    ),
  );
  const headRepo = `${pr.headRepositoryOwner?.login ?? owner}/${pr.headRepository?.name ?? repo.split("/")[1]}`;
  const login = await ghOut("api", "user", "--jq", ".login");
  const sha = pr.headRefOid;

  const [behindBy, tip, runs, checks, required, team, name, email] = await Promise.all([
    ghOut("api", `repos/${repo}/compare/${pr.baseRefName}...${sha}`, "--jq", ".behind_by").then(Number),
    run([...gh, "api", `repos/${headRepo}/git/ref/heads/${pr.headRefName}`, "--jq", ".object.sha"]).then((r) => {
      if (r.code === 0) return r.out;
      if (/404|Not Found/.test(r.err + r.out)) return null;
      throw new Error(`gh api git/ref failed: ${r.err || r.out}`);
    }),
    ghOut(
      "api",
      `repos/${repo}/actions/workflows/ci.yml/runs?head_sha=${sha}&per_page=30`,
      "--jq",
      "[.workflow_runs[] | {id, attempt: .run_attempt, headSha: .head_sha, status, conclusion, createdAt: .created_at, url: .html_url, title: .display_title}]",
    ).then((s) => JSON.parse(s)),
    checksOf(repo, sha),
    requiredOf(repo, pr.baseRefName),
    // Not a member answers 404; any failure counts as "not a maintainer" (fail closed).
    run([...gh, "api", `orgs/${owner}/teams/atlas-maintainers/memberships/${login}`, "--jq", ".state"]),
    run(["git", "config", "--get", "user.name"]).then((r) => r.out),
    run(["git", "config", "--get", "user.email"]).then((r) => r.out),
  ]);

  // A red run is worth a second look: one that only ended by infrastructure (issue #520) is a rerun to wait for, not a fix.
  const last = runFor(runs, sha);
  if (last?.status === "completed" && last.conclusion === "failure" && last.id !== undefined) {
    last.infra = infraOnly(await fetchJobs(repo, last.id, last.attempt ?? 1));
  }

  const tree = await ghOut("api", `repos/${repo}/git/commits/${sha}`, "--jq", ".tree.sha");
  // Best effort: against a stale origin ref the proof's base is still an ancestor of the branch, or it is refused.
  await run(["git", "fetch", "--quiet", "origin", pr.baseRefName]);
  const proof = localProof(process.cwd(), tree, `origin/${pr.baseRefName}`) ?? null;

  return {
    proof,
    repo,
    number: pr.number,
    title: pr.title,
    state: pr.state,
    isDraft: pr.isDraft,
    headBranch: pr.headRefName,
    headSha: sha,
    baseRef: pr.baseRefName,
    behindBy,
    branchTip: tip,
    runs,
    checks,
    required,
    linked: pr.closingIssuesReferences.map((i) => `${i.repository.owner.login}/${i.repository.name}#${i.number}`),
    signoff: name || email ? { name, email } : null,
    login,
    maintainer: team.code === 0 && team.out === "active",
    subject,
  };
}

function usage(msg: string): never {
  console.error(`pr:merge: ${msg}\nusage: bun run pr:merge <pr> [--subject <s>] [--dry-run] [--json]`);
  process.exit(2);
}

const args = process.argv.slice(2);
let pr = 0;
let subject: string | undefined;
let dry = false;
let json = false;
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (a === "--dry-run") dry = true;
  else if (a === "--json") json = true;
  else if (a === "--subject") subject = args[++i] ?? usage("--subject needs a value");
  else if (/^\d+$/.test(a) && !pr) pr = Number(a);
  else usage(`unexpected argument ${a}`);
}
if (!pr) usage("which pull request?");

function finish(out: { pr: number; decision: string; reasons: string[]; subject?: string; body: string; mergedSha?: string }): never {
  if (json) {
    console.log(JSON.stringify(out, null, 2));
  } else {
    console.log(`#${out.pr}: ${out.decision}${dry ? " (dry run)" : ""}`);
    for (const r of out.reasons) console.log(`  - ${r}`);
    if (out.subject) console.log(`\n${out.subject}\n\n${out.body}`);
    if (out.mergedSha) console.log(`\nmerged as ${out.mergedSha}`);
  }
  process.exit(out.decision === "refuse" ? 1 : 0);
}

let f: Facts;
try {
  f = await facts(pr, subject);
} catch (e) {
  finish({ pr, decision: "refuse", reasons: [e instanceof Error ? e.message : String(e)], body: "" });
}

const d = decide(f);
if (!json) {
  if (runFor(f.runs, f.headSha)?.title?.includes(CI_OFF)) console.log("CI is off, nothing was tested on GitHub");
  if (f.proof) console.log(`local proof: ${f.proof}`);
}
if (d.decision === "refuse" || dry) finish({ pr, ...d });

// --match-head-commit: a push that lands between the decision and the merge makes gh refuse instead of merging
// a commit CI never saw.
const merged = await run([
  ...gh,
  "pr",
  "merge",
  String(pr),
  "--squash",
  "--admin",
  "--match-head-commit",
  f.headSha,
  "--subject",
  d.subject,
  "--body",
  d.body,
]);
if (merged.code !== 0) finish({ pr, ...d, decision: "refuse", reasons: [`gh pr merge failed: ${merged.err || merged.out}`] });
const mergedSha = await ghOut("pr", "view", String(pr), "--json", "mergeCommit", "-q", ".mergeCommit.oid");
finish({ pr, ...d, mergedSha });
