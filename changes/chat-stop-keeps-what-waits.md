---
section: Fixed
areas: desktop, runtime
---
**Stop means stop with omp, and opencode reads each message once.** A stopped omp chat gave the model the messages that were still waiting; opencode got every message twice and could forget the conversation after a Stop. Words for a helper now say they wait until its model has them.
