---
section: Fixed
areas: cli
---
**A short `atlas` command ends when its work is done, not when the background update check does.** Every command but the long-lived ones starts a check of the newest release (`curl` to GitHub) and, at exit, waited for it: `atlas version` took as long as a slow or throttled GitHub (up to minutes, `curl` retries each request three times), which is what made commands wait on by scripts and tests hang for 180 s under load. The check now runs on a thread of its own that the exit does not wait for.
