---
section: Changed
areas: contributors
---
**A release no longer tests the same code twice.** The version bump commit counts as tested when it is provably only the bump of a fully tested commit, and `bun run release` names the full CI run it relies on instead of asking for a new one.
