---
section: Added
areas: cli, mcp
---
**`atlas update` leaves no stale agent integration behind.** Skills and the omp rule Atlas shipped earlier and no longer ships are removed (one you edited is kept and reported; `atlas skills status`, `atlas setup` and `atlas doctor` list them), OpenCode is refreshed with the other agents, an omp session moves to the new `atlas mcp` on its next call (Claude Code and Codex results ask for `/mcp reconnect atlas`), and `atlas setup` takes `--dry-run` and `--json`.
