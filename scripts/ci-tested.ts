// ci-tested.ts: prints `true` when <sha>, a push to main or release/*, has exactly the tree of a merged
// pull request head whose CI run passed. Then the push needs no second test run: the ruleset requires
// the branch to be up to date, so the squash commit's tree is the tree CI already tested.
// Anything else prints `false` and the full CI runs: no PR, a tree that differs (merged while behind,
// a direct push), no green run, or any API error. It never fails the job.
// Usage: bun scripts/ci-tested.ts <owner/repo> <sha>     (GH overrides the gh binary, for tests)
import { ghOut } from "./gh";

const [repo, sha] = process.argv.slice(2);
if (!repo || !sha) {
  console.error("usage: bun scripts/ci-tested.ts <owner/repo> <sha>");
  process.exit(1);
}
const get = (path: string, jq: string) => ghOut("api", `repos/${repo}/${path}`, "--jq", jq);

async function tested(): Promise<boolean> {
  const tree = await get(`git/commits/${sha}`, ".tree.sha");
  const head = await get(`commits/${sha}/pulls`, "[.[] | select(.merged_at != null)][0].head.sha // empty");
  if (!head) return false;
  if (!tree || tree !== (await get(`git/commits/${head}`, ".tree.sha"))) return false;
  const runs = await get(`actions/workflows/ci.yml/runs?head_sha=${head}&event=pull_request&status=success`, ".total_count");
  return /^[0-9]+$/.test(runs) && Number(runs) > 0;
}

console.log(
  await tested().catch((e) => {
    console.error(e instanceof Error ? e.message : String(e));
    return false;
  }),
);
