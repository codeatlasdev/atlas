---
section: Fixed
areas: runtime, cli
---
**Proxy: a request during a restart no longer fails with a `502` when the service comes up just after a refused connection.** A request that has already waited more than a second gets a fresh grace each time the run reports a new state, still bounded by the 30 s hold ([#1337](https://github.com/codeatlasdev/atlas/issues/1337)).
