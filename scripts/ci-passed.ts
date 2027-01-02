// ci-passed.ts: waits for the CI run (ci.yml) of <sha> and exits 0 only when it completed with success.
// A failed/cancelled run, no completed run within the poll budget, or nothing but API errors exits 1:
// the Release workflow and `bun run release` publish nothing that CI did not pass.
// One commit passes without waiting: a proven version bump (scripts/release-bump.ts) of a parent whose whole tree
// passed a full CI (scripts/ci-full.ts). It reads git in the current directory, so the history must be there.
// While CI is off a run says nothing: an alpha <tag> goes on and prints that nothing was tested (its proof is local,
// scripts/checks/proof.ts); any other release, or no tag, is refused until a dispatch tested the commit.
// Usage: bun scripts/ci-passed.ts <owner/repo> <sha> [tag]
//   GH overrides the gh binary (tests); CI_PASSED_POLL_SECS (default 30) and CI_PASSED_MAX_POLLS
//   (default 240, i.e. 2 h) control waiting.
import { fullRun } from "./ci-full";
import { ghCommand, run } from "./gh";
import { CI_OFF, MACOS_LEFT_OUT } from "./pr-merge-decide";
import { bumpParent } from "./release-bump";
import { channelOfTag } from "./release-version";

const [repo, sha, tag] = process.argv.slice(2);
if (!repo || !sha) {
  console.error("usage: bun scripts/ci-passed.ts <owner/repo> <sha> [tag]");
  process.exit(1);
}
const seconds = Number(process.env.CI_PASSED_POLL_SECS ?? 30);
const max = Number(process.env.CI_PASSED_MAX_POLLS ?? 240);

/** Whether CI was off for `commit`, and no run of it failed. */
async function offOn(commit: string): Promise<boolean> {
  const r = await run([...ghCommand(), "api", `repos/${repo}/actions/workflows/ci.yml/runs?head_sha=${commit}&per_page=30`, "--jq", '.workflow_runs[] | "\\(.conclusion) \\(.display_title)"']);
  return r.code === 0 && r.out.includes(CI_OFF) && !/^(failure|timed_out) /m.test(r.out);
}

const parent = bumpParent(process.cwd(), sha);
const tested = parent && (await fullRun(repo, parent).catch((e) => void console.error(e instanceof Error ? e.message : String(e))));
if (tested) {
  console.log(`CI passed for ${sha}: it is the version bump of ${parent}, fully tested in ${tested}`);
  process.exit(0);
}

for (let poll = 1; poll <= max; poll++) {
  const r = await run([
    ...ghCommand(),
    "api",
    `repos/${repo}/actions/workflows/ci.yml/runs?head_sha=${sha}&per_page=30`,
    "--jq",
    '.workflow_runs[] | "\\(.status) \\(.conclusion) \\(.html_url) \\(.display_title)"',
  ]);
  if (r.err) console.error(r.err);
  // A daily release's candidate starts no run. While CI is off its parent, a commit of main, says so for it.
  if (r.code === 0 && !r.out.trim() && parent && tag && channelOfTag(tag) === "alpha" && (await offOn(parent))) {
    console.log(`CI is off, nothing was tested on ${sha}`);
    process.exit(0);
  }
  if (r.code === 0) {
    // A run dispatched without macOS (ci.yml `run-name`) tested a topic branch, not this commit for a release.
    const full = r.out.split("\n").filter((line) => !line.includes(MACOS_LEFT_OUT));
    const newest = full.find((line) => !line.includes(CI_OFF)) ?? "";
    if (!newest && full.some((line) => line.includes(CI_OFF))) {
      if (tag && channelOfTag(tag) === "alpha") {
        console.log(`CI is off, nothing was tested on ${sha}`);
        process.exit(0);
      }
      console.error(`::error::CI is off, nothing was tested on ${sha}: only an alpha goes on without it. Dispatch one and run this again: gh workflow run CI --repo ${repo} --ref <branch or tag>`);
      process.exit(1);
    }
    const [state, conclusion, url] = newest.trim().split(/\s+/);
    if (state === "completed") {
      if (conclusion === "success") {
        console.log(`CI passed for ${sha}`);
        process.exit(0);
      }
      console.error(`::error::CI ${conclusion} for ${sha}: ${url}`);
      process.exit(1);
    }
  }
  if (poll < max) await Bun.sleep(seconds * 1000);
}
console.error(`::error::no completed CI run for ${sha} after ${max} polls`);
process.exit(1);
