---
section: Fixed
areas: cli
---
**Contributing: `bun run pr:merge` judges every check of the head, not only `ci.yml`.** It refuses while any check run or commit status of the exact head is queued, in progress, failed, timed out, cancelled with no later run replacing it, or waiting for approval, and when a check the base branch's ruleset requires (`CI`, `Signed-off-by`, `Conventional title`) has not run at all; each reason names the check, its state and the fix (wait, a `gh run rerun` line, or the link). `skipped` and `neutral` checks and a run cancelled by a later run of the same check (the `Pull request` workflow cancels itself on a title edit) pass. #1389 was merged 12 s after a title edit while its `Pull request` run was still going.
