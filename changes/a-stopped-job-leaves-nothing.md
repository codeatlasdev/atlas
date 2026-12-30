---
section: Fixed
areas: cli
---
**A stopped job leaves nothing running.** Stopping a job submitted with `atlas work run --heavy --detach` ends everything it started, so nothing goes on without a slot in the queue. `atlas machine queue status` no longer says that the process that submitted such a job is gone while it is there.
