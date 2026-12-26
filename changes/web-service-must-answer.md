---
section: Fixed
areas: cli, runtime
---
**A web service is not shown running before it answers.** A service with `open_url` or `open_key` and no `health:` whose port accepted connections but never replied showed as running while the page loaded for ever. It now stays starting, with the reason, until a request gets any reply; a slow first compile is not marked failed.
