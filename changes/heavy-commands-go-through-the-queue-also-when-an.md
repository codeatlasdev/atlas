---
section: Added
areas: cli
---
**Heavy commands go through the queue, also when an agent runs them directly.** Mark an action `heavy: true` in atlas.yaml, and Claude Code, Codex and omp are told the queued form of that command; `atlas heavy check` asks the same question.
