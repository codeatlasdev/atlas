---
section: Added
areas: cli
---
**The heavy queue sees memory pressure and knows how much each job takes.** `atlas run --heavy` also waits while swap grows or the system reports memory pressure, starts a job beside others only when its usual peak fits, and `atlas heavy status` says which of these holds a job.
