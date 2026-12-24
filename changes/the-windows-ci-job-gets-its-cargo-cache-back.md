---
section: Changed
areas: contributors
---
**The Windows CI job gets its cargo cache back.** Only a push to `main` saves a cache, and the Windows job was skipped on exactly those pushes, so it compiled for 9 to 12 minutes on every pull request. The AG-UI client test also reuses the build of the job it runs in.
<!-- internal -->
