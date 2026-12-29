---
section: Fixed
areas: linux
---
**Atlas Desktop on Linux keeps its connection to the session bus.** Another program could cut it off, or make it use up memory, with one malformed message: notifications then stopped until a restart. The libraries that read those messages are updated (RUSTSEC-2026-0724, RUSTSEC-2026-0740, RUSTSEC-2026-0741). [#1546](https://github.com/codeatlasdev/atlas/issues/1546)
