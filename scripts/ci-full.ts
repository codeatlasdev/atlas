// ci-full.ts: which CI run, if any, tested the whole of a commit's tree: every job, macOS included, none left out by the
// changed paths. That is a dispatched run on the commit, or the run of the merged pull request whose head has exactly
// its tree. `bun run release` demands one before it bumps the version.
// Usage: bun scripts/ci-full.ts <owner/repo> <sha> <branch>     (GH overrides the gh binary, for tests)
// Exit 0 and the run's URL; exit 1 and the dispatch that would make one (also on any API error).
import { ghOut } from "./gh";
import { CI_OFF, MACOS_LEFT_OUT } from "./pr-merge-decide";

/** Skipped on every pull request whatever it changes (ci.yml `rust-linux-arm64`): the release builds it again. */
const NEVER_ON_PULL_REQUESTS = "Rust (Linux aarch64 CLI)";

/** The URL of a full, green CI run of `sha`'s tree, or undefined. Throws on an API error. */
export async function fullRun(repo: string, sha: string): Promise<string | undefined> {
  const get = (path: string, jq: string) => ghOut("api", `repos/${repo}/${path}`, "--jq", jq);

  async function full(headSha: string, event: "workflow_dispatch" | "pull_request"): Promise<string | undefined> {
    const runs = await get(
      `actions/workflows/ci.yml/runs?head_sha=${headSha}&event=${event}&status=success&per_page=30`,
      '.workflow_runs[] | "\\(.id)\\t\\(.html_url)\\t\\(.display_title)"',
    );
    for (const run of runs.split("\n").filter(Boolean)) {
      const [id, url, title = ""] = run.split("\t");
      if (title.includes(MACOS_LEFT_OUT) || title.includes(CI_OFF)) continue;
      const [total, ...jobs] = (await get(`actions/runs/${id}/jobs?filter=latest&per_page=100`, '.total_count, (.jobs[] | "\\(.conclusion)\\t\\(.name)")')).split("\n");
      const ran = jobs.map((j) => j.split("\t") as [string, string]);
      const whole = ran.every(([c, name]) => c === "success" || c === "neutral" || (c === "skipped" && event === "pull_request" && name === NEVER_ON_PULL_REQUESTS));
      if (Number(total) === ran.length && whole && ran.some(([c, name]) => c === "success" && name === "Rust (macOS)")) return url;
    }
  }

  const dispatched = await full(sha, "workflow_dispatch");
  if (dispatched) return dispatched;
  const head = await get(`commits/${sha}/pulls`, "[.[] | select(.merged_at != null)][0].head.sha // empty");
  if (!head) return;
  const tree = await get(`git/commits/${sha}`, ".tree.sha");
  if (tree && tree === (await get(`git/commits/${head}`, ".tree.sha"))) return full(head, "pull_request");
}

if (import.meta.main) {
  const [repo, sha, branch] = process.argv.slice(2);
  if (!repo || !sha || !branch) {
    console.error("usage: bun scripts/ci-full.ts <owner/repo> <sha> <branch>");
    process.exit(1);
  }
  const url = await fullRun(repo, sha).catch((e) => void console.error(e instanceof Error ? e.message : String(e)));
  if (url) {
    console.log(`full CI of this tree: ${url}`);
    process.exit(0);
  }
  console.error(`✗ no full CI run of the tree of ${sha} (every job, macOS included, none skipped by path). Dispatch one:
  gh workflow run CI --repo ${repo} --ref ${branch}
then run the release again: it waits for that run.`);
  process.exit(1);
}
