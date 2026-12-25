---
section: Fixed
areas: cli, desktop
---
**A new worktree no longer runs another branch's build.** Cloning `target/` could make Cargo take the main checkout's build as fresh. Atlas now leaves the builds of your own crates out of the clone and keeps the dependencies; when it does not recognise the layout of `target/` it does not clone it and says why. `atlas wt seed --from <checkout> --to <worktree>` does the same by hand.
