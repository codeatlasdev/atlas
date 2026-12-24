---
section: Changed
areas: contributors
---
**`pr:merge` works with a merge queue.** Once the queue is on for `main` it queues instead of merging, so a branch no longer needs a base merge just for being behind; macOS then runs in the queue, or on a pull request with the label `ci: macos`. Agents are also refused enqueueing, as they are refused merging.
