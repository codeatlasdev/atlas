---
section: Fixed
areas: cli, mcp, runtime
---
**A worktree's stack stays in its own worktree.** An agent that starts the stack from a terminal in a worktree made by Atlas now gets that worktree's port offset. `health:` and `open_url:` accept `${self.port}` and `${api.url}`, so an HTTP health check works with `port: auto`. A compose database whose port another checkout holds is marked failed, instead of answering with the other checkout's data.
