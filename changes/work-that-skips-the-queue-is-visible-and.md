---
section: Added
areas: cli
---
**Work that skips the queue is visible, and abandoned jobs leave it.** `atlas machine why` lists test suites and builds running without a slot, with the queued command and the line for atlas.yaml; a job still waiting whose submitter died no longer runs for nobody.
