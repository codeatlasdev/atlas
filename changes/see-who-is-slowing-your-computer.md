---
section: Added
areas: cli, mcp
---
**See who is slowing your computer.** `atlas machine why` groups CPU and memory by owner (agent session, project, what it runs) and lists everything else as outside Atlas; `atlas machine status` shows load, memory, disk and the job queue. Agents get the same report from the `atlas_machine_why` tool. `atlas machine incidents` shows the last times memory ran out and what held it.
