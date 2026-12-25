---
section: Changed
areas: desktop, contributors
---
**The frontend is formatted by `bun fmt`, not Prettier.** Checking the whole desktop frontend takes 0.06 s instead of 51 s on a loaded Mac, needs no installed packages, and its options are in `apps/desktop/bunfig.toml`. The files on `main` stay as they are, apart from one line break.
<!-- internal -->
