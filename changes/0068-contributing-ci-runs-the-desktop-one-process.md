---
section: Fixed
areas: cli
---
**Contributing: CI runs the desktop one-process suites beside the parallel suite, and a rerun someone else started no longer turns the lost-runner workflow red.** `Desktop frontend + skills` ended at 19.5 of its 20 minutes (5 jobs cancelled in 10 days); its three serial `test-one-process` modes are now three `Desktop one-process` jobs and the longest job takes about 11 min. "Rerun failed jobs that lost or never got a runner" failed 5 times on `main` on GitHub's "This workflow is already running" and now succeeds; it also prints how many macOS jobs found no runner.
