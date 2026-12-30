---
section: Added
areas: cli
---
**Agents cannot lose your work, in any project.** The hook `atlas setup` installs now decides tool calls itself: it refuses changes to other people's worktrees and checkouts, a shared `git stash`, force-push and deleting remote branches. `agents: { guard: strict }` in `atlas.yaml` also keeps agents inside their own worktree and away from merges and protected branches.
