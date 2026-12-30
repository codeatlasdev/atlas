---
name: atlas-desktop
description: Use when Atlas Desktop is open and you need to create/list/remove worktrees, drive terminals or the embedded browser, or open files and diffs from a script or agent session.
metadata:
  version: "1.0.0"
---

# Atlas Desktop automation

Atlas Desktop exposes worktree management, terminals, browser and file navigation through the `atlas work`, `atlas term`, `atlas app browser` and `atlas app open` CLI commands when the app is running (`atlas app`).

## Rules

- **Never kill a pty of another agent's session**: check `atlas term ls` first; tabs with an `agent` column belong to a running agent.
- `atlas work new` runs the setup script before it answers (it can take minutes). Worktrees work with the app closed.
- `browser snapshot` → `browser click @eN` → `browser snapshot` is the safe loop; refs expire after each snapshot.
- Verify changes by reading the file (`atlas app open`) or the terminal output, not by re-running the command.

## Worktrees

```bash
# List all worktrees of this repository (git's, so also the ones Atlas did not make)
atlas work ls --json

# A ready worktree, locked for you, with an agent in the app
atlas work new fix-login --open --agent omp --prompt "fix the login bug" --json
# → {"ok":true,"path":"…","branch":"…",…}

# Resolve the worktree from inside a checkout (needs the app)
atlas work current --json     # or atlas work current /path/to/file

# Back up uncommitted work, then remove (only with proof; the branch stays)
atlas work save fix-login
atlas work done fix-login
atlas work restore fix-login   # bring it back
```

A refusal is `{"ok":false,"code":"…","next":"…"}`: run `next`, never remove the folder by hand.

## Terminals

```bash
# List terminals (pty, state, label, agent, worktree)
atlas term ls --json

# Send a prompt (agent) or raw text (plain terminal)
atlas term send <pty> "explain this code" --enter
# From an agent, only into ANOTHER agent that is idle or working. Refused (exit 3, term.agent_refused):
# your own terminal, a plain shell, an agent waiting for approval or an answer, an unknown state, control keys (only text is typed).

# Read last 200 lines (ANSI stripped)
atlas term read <pty> --lines 50

# Wait until idle (agent done / no output for 2 s)
atlas term wait <pty> --for idle --timeout 300

# Wait until the process exits
atlas term wait <pty> --for exit --timeout 60

# Kill (also removes the scrollback)
atlas term kill <pty>

# `git push`, commit signing, SSH or `open` fail since macOS opened a new login: run them through the terminal host
atlas term run -- git push
```

## Browser automation

The loop: snapshot → get @refs → click/fill → snapshot.

```bash
# Navigate to a URL (opens an embedded browser tab)
atlas app browser goto http://localhost:3000 --json

# Take an accessibility snapshot (returns nodes with @eN refs)
atlas app browser snapshot --json

# Click an element
atlas app browser click @e3

# Fill a form field
atlas app browser fill @e5 "user@example.com"

# Screenshot the current page (returns the PNG path)
atlas app browser screenshot
```

## Files

```bash
# Open a file in the editor tab (by relative path)
atlas app open src/main.ts --worktree /path/to/checkout

# Open the Diff/Changes tab
atlas app diff --worktree /path/to/checkout
```

## Settings read by the CLI

- `agentPermissions`: `manual` (default) or `yolo`, whether agents auto-approve tool calls.
- `branchPrefix`: `git-username` (default), `custom`, `none`.
- `workspaceDir`: where new worktrees are created (default `~/.atlas/worktrees`).

## What the CLI cannot do

These require the app UI or another tool:

- Accept approval prompts that an agent in `manual` mode raised (⌘-click in the app).
- Operate the native Design Mode (use the app to capture UI elements).
- Control the right sidebar or Settings (use ⌘⌥B / ⌘,).
