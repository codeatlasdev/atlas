---
section: Fixed
areas: desktop, runtime
---
**Very long output lines from actions no longer use up memory.** The runner keeps at most 1 MB per run for clients that attach later, and the desktop 8 MB per run; the oldest lines go first.
