---
section: Added
areas: contributors
---
**A maintainer can trust the agents of one machine once.** `git config --global atlas.maintainerOk merge,push` lifts those guards for every agent session on that machine, the ones already running too, until `git config --global --unset atlas.maintainerOk`. A repository's own config does not count, and agents cannot change it.
<!-- internal -->
