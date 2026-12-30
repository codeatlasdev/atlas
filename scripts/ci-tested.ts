// ci-tested.ts: prints `true` when <sha>, a push to main or release/*, has exactly the tree of a merged
// pull request head whose CI run passed. Then the push needs no second test run: the ruleset requires
// the branch to be up to date, so the squash commit's tree is the tree CI already tested.
// Also `true` for the version bump of `bun run release` (scripts/release-bump.ts proves it is nothing else)
// on a parent whose whole tree passed a full CI (scripts/ci-full.ts).
// Anything else prints `false` and the full CI runs: no PR, a tree that differs (merged while behind,
// a direct push), no green run, or any API error. It never fails the job.
// Usage: bun scripts/ci-tested.ts <owner/repo> <sha>     (GH overrides the gh binary, for tests)
import { fullRun } from "./ci-full";
import { ghOut } from "./gh";
import { CI_OFF } from "./pr-merge-decide";
import { bumpParent } from "./release-bump";

const [repo, sha] = process.argv.slice(2);
if (!repo || !sha) {
  console.error("usage: bun scripts/ci-tested.ts <owner/repo> <sha>");
  process.exit(1);
}
const get = (path: string, jq: string) => ghOut("api", `repos/${repo}/${path}`, "--jq", jq);

async function merged(): Promise<boolean> {
  const tree = await get(`git/commits/${sha}`, ".tree.sha");
  const head = await get(`commits/${sha}/pulls`, "[.[] | select(.merged_at != null)][0].head.sha // empty");
  if (!head) return false;
  if (!tree || tree !== (await get(`git/commits/${head}`, ".tree.sha"))) return false;
  const titles = await get(`actions/workflows/ci.yml/runs?head_sha=${head}&event=pull_request&status=success`, ".workflow_runs[].display_title");
  // A run while CI was off is green and tested nothing.
  return titles.split("\n").some((t) => t !== "" && !t.includes(CI_OFF));
}

async function tested(): Promise<boolean> {
  if (await merged()) return true;
  const parent = bumpParent(process.cwd(), sha!);
  return parent !== undefined && (await fullRun(repo!, parent)) !== undefined;
}

console.log(
  await tested().catch((e) => {
    console.error(e instanceof Error ? e.message : String(e));
    return false;
  }),
);
