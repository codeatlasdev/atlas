---
section: Fixed
areas: crew, security
---
**Crew: two local accounts can no longer make a GitHub delivery fail.** The webhook's room for delivery bodies keeps a 16 MiB reserve for the local user whose delivery hostd last accepted (your HTTPS front end); everyone else shares the other 16 MiB ([#1205](https://github.com/codeatlasdev/atlas/issues/1205)).
<!-- internal -->
