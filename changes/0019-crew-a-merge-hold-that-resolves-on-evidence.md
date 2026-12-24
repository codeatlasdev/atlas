---
section: Added
areas: crew
---
**Crew: a merge hold that resolves on evidence.** A `hold` rule on `pr_merge` takes `conditions` (`checks: required_green`, `review: {by_crewmate}`, `labels: {all_of}`, `paths: {none_of}`): hostd reads the pull request from GitHub when `gh pr merge` is called, and when every condition is true the hold becomes an allow for that call. One false, a failed read, a merge hostd cannot read (`--auto`, `--admin`, no number) or a task that a stranger's or an end user's text started or reached holds it, with the card naming the failing condition in your language (Desktop and the phone word it from a stable `code`, `why` stays English in the audit and `--json`); the audit records which conditions passed, and `atlas crew dry-run` shows what a merge requires. A crewmate's review counts only when hostd saw that crewmate's own call post it (a stranger's approval, even with the crewmate's marker in it, never does), and a crewmate's own pull request never passes `review`: GitHub takes no approval from its author.
Try: Run `atlas crew dry-run` with a policy file whose `pr_merge` hold has `conditions`, and read what a merge needs before it runs.
