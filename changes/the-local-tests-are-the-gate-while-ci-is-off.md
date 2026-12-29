---
section: Changed
areas: contributors
---
**Your local checks are the gate while CI is off.** `bun run check:changed` runs the tests of what you changed and records a proof that `bun run pr:merge` and an alpha release demand, and a CI run that was off is never reported as passed.
