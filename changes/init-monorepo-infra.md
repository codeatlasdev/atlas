---
section: Fixed
areas: cli, runtime
---
**`atlas init` reads a monorepo's infrastructure and ports.** A package that only brings up Docker Compose was written as one more app, its database and cache were missing, and every app got `port: auto` even when the env examples name the port the others call it on. Compose is now the `infra`, its published ports are services, and those ports are fixed.
