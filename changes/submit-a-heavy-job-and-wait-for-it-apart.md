---
section: Added
areas: cli
---
**Submit a heavy job and wait for it apart.** `atlas run --heavy --detach` returns a job id at once and `atlas heavy wait <id>` follows it, so an agent's tool time limit no longer kills the wait; the job ends with the session that submitted it. Over MCP: `atlas_heavy_submit` and `atlas_heavy_wait`.
