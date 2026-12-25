---
section: Fixed
areas: cli
---
**A heavy job no longer waits for load the queue did not start.** `atlas run --heavy` holds a job for load only while other heavy jobs run beside it, and a job that is held takes no slot. The memory gate is unchanged.
