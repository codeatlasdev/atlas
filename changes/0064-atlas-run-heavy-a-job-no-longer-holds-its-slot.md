---
section: Fixed
areas: cli, desktop
---
**`atlas run --heavy`: a job no longer holds its slot idle for 10 minutes.** The load gate judged the 5-minute average, which counts builds that have ended and the queue's own jobs, so on a busy machine each job waited its full time and then ran anyway. It now reads the lower of the 1 and 5-minute averages, leaves out the share of the heavy jobs beside it, and waits at most 2 minutes. The memory gate and the number of slots are unchanged.
