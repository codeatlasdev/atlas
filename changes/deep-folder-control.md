---
section: Fixed
areas: runtime
---
**A project in a very deep folder can be controlled.** `atlas dev` there ran its services, while `atlas down`, `atlas dev --status` and agents said that nothing was running: the path of its control socket was longer than macOS and Linux allow. The socket now gets a short name, and a socket that cannot be opened is said in the log. [#1475](https://github.com/codeatlasdev/atlas/issues/1475)
