---
section: Fixed
areas: contributors, crew
---
**Agent guards: omp's edits, renames and unreadable targets can no longer touch another checkout.** The guard reads the files of omp's `edit` and `lsp`, refuses a destructive git command or bulk delete whose target it cannot resolve, and refuses removing a worktree your session did not lock; crew and `bun run land` worktrees are now locked.
