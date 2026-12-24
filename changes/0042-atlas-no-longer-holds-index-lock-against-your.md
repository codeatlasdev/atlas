---
section: Fixed
areas: desktop, runtime
---
**Atlas no longer holds `index.lock` against your own git.** The status it polls rewrote the repository's index on the side, so a `git add` or commit at the same moment could fail.
