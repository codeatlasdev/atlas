---
section: Added
areas: cli
---
**Agents no longer stop with their work unchecked.** In a project that declares checks, a turn that edited files runs the light ones when it ends and sends the agent back with a failure, twice at most. A service that failed is mentioned once, with its last error. `agents: { stop_gate: false }` turns it off; run `atlas setup` again to get it.
