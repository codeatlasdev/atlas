---
title: "Run several coding agents at once"
description: "How to run several Claude Code or Codex agents in parallel on one project: git worktrees by hand, what breaks at the second agent (ports, .env, database), and how to keep track of who needs you."
---

# Run several Claude Code or Codex agents at once

One agent in one folder is easy. With two, they edit the same files. With three, you no longer know which one finished and which one waits for you. This page solves it by hand first, with nothing but git, and then with Atlas.

## By hand: one git worktree per agent

A git worktree is a second folder of the same repository, on its own branch. Agents in different worktrees cannot overwrite each other.

```bash
git worktree add ../shop-coupon -b coupon
git worktree add ../shop-checkout -b checkout

cd ../shop-coupon && claude      # first terminal
cd ../shop-checkout && codex     # second terminal
```

When a branch is merged, remove its folder:

```bash
git worktree remove ../shop-coupon
```

For changes in text and small fixes this is enough, and it costs nothing.

## What breaks at the second agent

| What you see | Why | What to do |
|---|---|---|
| `EADDRINUSE`, or the agent tests the other one's app | both start the same port | give each folder its own port |
| The app does not start in the new folder | `.env` and other untracked files are not in a new worktree | copy or link them |
| A test fails because of the other agent's data | both use the same database | one database per folder ([how](worktree-environments.md#a-database-per-worktree)) |
| Modules not found | dependencies are not in a new worktree | install them in each folder |
| An agent waited twenty minutes for a yes | it asked in a window you were not looking at | a place that lists who waits |

## With Atlas

[Atlas](introduction.md) is a free, open-source app for macOS, Windows and Linux that takes care of that list.

- **One list of agents.** Claude Code, Codex, omp and OpenCode together. The ones that wait for you come first.
- **A worktree per task**, made for you, with its own ports.
- **The app running in each one.** With an `atlas.yaml`, services start in order, and the agent reads their logs and restarts them by itself ([One environment per worktree](worktree-environments.md)).
- **You approve what matters**, on the computer or on the phone.

[Install it](installation.md), open your project and ask for the first thing: [Getting started](getting-started.md). It is in alpha: expect bugs.

## How many agents are worth it

As many as you can review. Agents write faster than people read, so the limit is usually your attention, not the machine. Start with two tasks that touch different parts of the project.
